use super::{
    review::{replay, Probe, Review, POLICIES},
    scenario::{self, DEMO},
};
use ferrumbook_core::{Side, Trade};

const DEEP: &str = include_str!("../../../docs/deep.csv");

fn parse(rows: &str) -> Vec<scenario::Input> {
    scenario::parse(&format!("{}\n{rows}", DEMO.lines().next().unwrap())).unwrap()
}

#[test]
fn one_lot_witness_is_separate_from_original_taker() {
    let inputs = scenario::parse(DEMO).unwrap();
    let report = Review::run(&inputs);
    assert_eq!(
        (report.state, report.queue, report.trade),
        (Some(4), Some(4), Some(6))
    );
    assert_eq!(report.verdict, "policy_difference");
    let p = Probe::run(&inputs, 5, 1);
    assert_eq!(p.verdict, "minimum_witness");
    assert_eq!(p.quantity, Some(1));
    assert!(inputs
        .iter()
        .all(|i| i.order() != p.synthetic_id && i.id != p.synthetic_id));
    for (i, maker) in [40, 30].into_iter().enumerate() {
        assert_eq!(
            p.fills[i],
            [Trade {
                maker,
                taker: p.synthetic_id,
                price: 100,
                quantity: 1
            }]
        );
    }
    assert_eq!(report.frames.len(), 6);
    assert_eq!(report.frames[5].a.receipt.new_trades()[0].taker, 50);
}

#[test]
fn five_lots_are_common_and_six_are_sufficient() {
    let inputs = scenario::parse(DEEP).unwrap();
    let r = Review::run(&inputs);
    assert_eq!((r.queue, r.trade), (Some(4), None));
    for cap in 1..=5 {
        let p = Probe::run(&inputs, 4, cap);
        assert_eq!(p.verdict, "no_difference_within_bound");
        assert_eq!(p.fills[0], p.fills[1]);
        assert_eq!(p.fills[0][0].maker, 90);
        assert_eq!(p.fills[0][0].quantity, cap);
    }
    let p = Probe::run(&inputs, 4, 100);
    assert_eq!(p.verdict, "minimum_witness");
    assert_eq!(p.quantity, Some(6));
    assert_eq!(p.fills[0][0], p.fills[1][0]);
    assert_eq!((p.fills[0][1].maker, p.fills[1][1].maker), (40, 30));
}

#[test]
fn priority_stamp_can_change_without_changing_queue_order() {
    let inputs = parse("1,1,new,1,sell,80,2,\n2,2,amend_remaining,1,,,,1");
    let r = Review::run(&inputs);
    assert_eq!((r.state, r.queue, r.trade), (Some(2), None, None));
    assert_eq!(
        Probe::run(&inputs, 2, 3).verdict,
        "no_difference_within_bound"
    );
}

#[test]
fn empty_asks_and_deeper_levels_are_not_buy_witnesses() {
    let inputs = parse("1,1,new,1,buy,70,5,\n2,2,cancel,1,,,,");
    let p = Probe::run(&inputs, 2, 3);
    assert_eq!(p.verdict, "no_common_best_ask");
    assert_eq!(p.quantity, None);
    let inputs = scenario::parse(&DEEP.replace("90,sell,100", "90,sell,99")).unwrap();
    let p = Probe::run(&inputs, 4, 100);
    assert_eq!(p.price, Some(99));
    assert_eq!(p.verdict, "no_difference_within_bound");
    assert_eq!(p.fills[0].len(), 1);
}

#[test]
fn huge_common_prefix_does_not_overflow_or_expand_lot_by_lot() {
    let inputs = scenario::parse(&DEEP.replace("100,5,", "100,9223372036854775807,")).unwrap();
    let p = Probe::run(&inputs, 4, i64::MAX);
    assert_eq!(p.quantity, Some(i64::MAX));
    assert_eq!(p.verdict, "no_difference_within_bound");
}

#[test]
fn tracing_has_no_effect_on_business_results() {
    let inputs = scenario::parse(&format!(
        "{DEMO}7,7,cancel,40,,,,\n8,7,cancel,40,,,,\n9,8,new,99,buy,100,-1,\n10,8,cancel,30,,,,"
    ))
    .unwrap();
    let report = Review::run(&inputs);
    for (i, policy) in POLICIES.into_iter().enumerate() {
        let plain = replay(&inputs, policy, |_, _| {});
        // Independent delivery loop checks every receipt, including conflicts,
        // which deliberately have no entry of their own in session history.
        let mut direct = ferrumbook_core::Session::with_policy(policy);
        for f in &report.frames {
            let x = f.input;
            let expected = direct.process(x.seq, 0, x.id, x.command).unwrap();
            assert_eq!([&f.a, &f.b][i].receipt, expected);
            assert_eq!(plain.result(x.id), direct.result(x.id));
        }
        for x in &inputs {
            assert_eq!(plain.status(x.order()), direct.status(x.order()));
        }
        for side in [Side::Buy, Side::Sell] {
            assert!(plain
                .book()
                .queue(side, 100)
                .eq(direct.book().queue(side, 100)));
        }
    }
}

#[test]
fn bad_structure_is_distinct_from_business_rejection() {
    assert!(scenario::parse("price,depth\n100,3")
        .unwrap_err()
        .contains("insufficient evidence"));
    for bad in [
        DEMO.replace("1,1,new", "2,1,new"),
        DEMO.replace("sell", "ask"),
        DEMO.replace(",,,,4", ",sell,,,4"),
        DEMO.replace(",40,", ",invalid,"),
    ] {
        assert!(scenario::parse(&bad).is_err());
    }
    let inputs = parse("1,1,new,99,buy,10,-1,");
    let report = Review::run(&inputs);
    assert_eq!(
        report.frames[0].a.receipt.result.outcome,
        ferrumbook_core::Outcome::InvalidOrder
    );
}
