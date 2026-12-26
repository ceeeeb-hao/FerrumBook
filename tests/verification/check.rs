use super::model::{Decision, Model};
use ferrumbook_core::{AmendPolicy, Command, CommandResult, OrderState, Outcome, Session, Side};
use std::{collections::BTreeSet, fmt};

pub type Input = (u64, Command);

// Format only on failure. IOC prefixes extend the review CSV vocabulary.
struct Prefix<'a> {
    policy: AmendPolicy,
    rows: &'a [Input],
    case: &'a str,
}

impl fmt::Display for Prefix<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} {:?} seq={}", self.case, self.policy, self.rows.len())?;
        writeln!(
            f,
            "seq,command_id,operation,order_id,side,price,quantity,remaining"
        )?;
        for (i, (id, cmd)) in self.rows.iter().enumerate() {
            write!(f, "{},{id},", i + 1)?;
            match cmd {
                Command::Ioc {
                    order_id,
                    side,
                    price,
                    quantity,
                }
                | Command::New {
                    order_id,
                    side,
                    price,
                    quantity,
                } => {
                    let name = match side {
                        Side::Buy => "buy",
                        Side::Sell => "sell",
                    };
                    let op = if matches!(cmd, Command::Ioc { .. }) {
                        "ioc"
                    } else {
                        "new"
                    };
                    writeln!(f, "{op},{order_id},{name},{price},{quantity},")?;
                }
                Command::Cancel { order_id } => writeln!(f, "cancel,{order_id},,,,")?,
                Command::AmendRemaining {
                    order_id,
                    remaining,
                } => writeln!(f, "amend_remaining,{order_id},,,,{remaining}")?,
            }
        }
        Ok(())
    }
}

fn decision(actual: &CommandResult, expected: &Decision, prefix: &Prefix<'_>) {
    assert_eq!(actual.seq, expected.source, "field=source {prefix}");
    assert_eq!(actual.outcome, expected.outcome, "field=outcome {prefix}");
    assert_eq!(actual.trades, expected.fills, "field=trades {prefix}");
    assert_eq!(
        actual.remaining, expected.remaining,
        "field=remaining {prefix}"
    );
    assert_eq!(
        actual.cancelled, expected.cancelled,
        "field=cancelled {prefix}"
    );
    assert_eq!(
        actual.amendment.as_deref(),
        expected.amendment.as_ref(),
        "field=amendment {prefix}"
    );
}

fn state(s: &Session, m: &Model, prices: &BTreeSet<i64>, volume: i128, prefix: &Prefix<'_>) {
    let book = s.book();
    if let (Some(bid), Some(ask)) = (book.best_price(Side::Buy), book.best_price(Side::Sell)) {
        assert!(bid < ask, "crossed book {prefix}");
    }
    let mut visible = BTreeSet::new();
    for side in [Side::Buy, Side::Sell] {
        assert_eq!(
            book.best_price(side),
            m.best_price(side),
            "field=best {side:?} {prefix}"
        );
        for &price in prices {
            let queue: Vec<_> = book
                .queue(side, price)
                .map(|o| (o.id, o.remaining))
                .collect();
            assert_eq!(
                queue,
                m.queue(side, price),
                "field=queue {side:?} price={price} {prefix}"
            );
            for (id, lots) in queue {
                assert!(
                    lots > 0 && visible.insert(id),
                    "duplicate or empty resting order {prefix}"
                );
            }
        }
    }
    let mut buys = 0;
    let mut sells = 0;
    for (&id, want) in &m.orders {
        let got = s
            .status(id)
            .unwrap_or_else(|| panic!("missing order {id} {prefix}"));
        assert_eq!(
            (
                got.order_id,
                got.side,
                got.price,
                got.quantity,
                got.created_seq
            ),
            (id, want.side, want.price, want.original, want.created),
            "field=order {id} {prefix}"
        );
        assert_eq!(
            (
                got.filled,
                got.reduced,
                got.increased,
                got.cancelled,
                got.remaining()
            ),
            (
                want.filled,
                want.reduced,
                want.increased,
                want.cancelled,
                want.left
            ),
            "field=lots {id} {prefix}"
        );
        assert_eq!(got.priority, want.priority, "field=priority {id} {prefix}");
        let expected_state = match (want.left, want.cancelled, want.filled) {
            (0, 0, _) => OrderState::Filled,
            (0, _, _) => OrderState::Cancelled,
            (_, _, 0) => OrderState::Open,
            _ => OrderState::PartiallyFilled,
        };
        assert_eq!(got.state(), expected_state, "field=state {id} {prefix}");
        assert_eq!(
            visible.contains(&id),
            want.left > 0,
            "field=membership {id} {prefix}"
        );
        // Use the independently maintained leaves, not the core's derived
        // remaining() on both sides of this conservation check.
        assert_eq!(
            i128::from(got.quantity) + got.increased,
            got.filled + got.reduced + i128::from(got.cancelled) + i128::from(want.left),
            "quantity conservation {id} {prefix}"
        );
        match got.side {
            Side::Buy => buys += got.filled,
            Side::Sell => sells += got.filled,
        }
    }
    assert_eq!(
        (buys, sells),
        (volume, volume),
        "new effects vs filled lots {prefix}"
    );
}

pub fn compare(case: &str, policy: AmendPolicy, inputs: &[Input]) -> Model {
    compare_with_checkpoints(case, policy, inputs, &[])
}

pub fn compare_with_checkpoints(
    case: &str,
    policy: AmendPolicy,
    inputs: &[Input],
    cuts: &[usize],
) -> Model {
    let mut s = Session::with_policy(policy);
    let mut m = Model::new(policy);
    let mut prices = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut volume = 0i128;
    for (i, &(id, cmd)) in inputs.iter().enumerate() {
        let seq = i as u64 + 1;
        let prefix = Prefix {
            policy,
            rows: &inputs[..=i],
            case,
        };
        let want = m.deliver(seq, id, cmd);
        let got = s
            .process(seq, 0, id, cmd)
            .unwrap_or_else(|e| panic!("{e} {prefix}"));
        let retry = want.source != seq;
        assert_eq!(
            (s.watermark(), got.seq, got.command_id, got.replayed),
            (seq, seq, id, retry),
            "field=delivery {prefix}"
        );
        decision(&got.result, &want, &prefix);
        decision(
            s.result(id)
                .unwrap_or_else(|| panic!("missing receipt {id} {prefix}")),
            &m.history[&id].1,
            &prefix,
        );

        let fresh = if retry {
            &[][..]
        } else {
            want.fills.as_slice()
        };
        assert_eq!(got.new_trades(), fresh, "field=new_trades {prefix}");
        assert_eq!(
            got.newly_cancelled(),
            if retry { 0 } else { want.cancelled },
            "field=new_cancel {prefix}"
        );
        let change = want
            .amendment
            .as_ref()
            .filter(|a| !retry && a.remaining != a.previous_remaining);
        assert_eq!(got.new_amendment(), change, "field=new_amendment {prefix}");
        for (index, t) in got.new_trades().iter().enumerate() {
            assert!(
                seen.insert((got.result.seq, index)),
                "duplicate fill {prefix}"
            );
            assert!(
                t.quantity > 0 && t.maker != t.taker,
                "invalid fill {prefix}"
            );
            volume += i128::from(t.quantity);
        }
        let order_id = match cmd {
            Command::Ioc {
                order_id, price, ..
            }
            | Command::New {
                order_id, price, ..
            } => {
                prices.insert(price);
                order_id
            }
            Command::Cancel { order_id } | Command::AmendRemaining { order_id, .. } => order_id,
        };
        if want.outcome != Outcome::Accepted && !m.orders.contains_key(&order_id) {
            assert!(
                s.status(order_id).is_none(),
                "rejection reserved order {prefix}"
            );
        }
        state(&s, &m, &prices, volume, &prefix);
        if cuts.contains(&(i + 1)) {
            // The independent linear model never restarts.
            s = Session::from_snapshot(&s.snapshot(), 0, policy).unwrap();
            state(&s, &m, &prices, volume, &prefix);
            for (&id, (_, expected)) in &m.history {
                decision(
                    s.result(id).expect("missing first result"),
                    expected,
                    &prefix,
                );
            }
        }
    }
    // Later fills and cancellations must not rewrite unrelated receipts.
    // Also compare the public history query, including accepted no-ops.
    let prefix = Prefix {
        policy,
        rows: inputs,
        case,
    };
    for (&id, (_, expected)) in &m.history {
        let saved = s
            .result(id)
            .unwrap_or_else(|| panic!("lost receipt {id} {prefix}"));
        decision(saved, expected, &prefix);
    }
    for &id in m.orders.keys() {
        let mut expected: Vec<_> = m
            .history
            .values()
            .filter_map(|(_, r)| r.amendment.as_ref())
            .filter(|a| a.order_id == id)
            .collect();
        expected.sort_by_key(|a| a.seq);
        assert_eq!(
            s.amendments(id),
            expected,
            "field=order_history {id} {prefix}"
        );
    }
    m
}
