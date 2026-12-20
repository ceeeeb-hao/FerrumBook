#[path = "../examples/support/mod.rs"]
mod support;

use ferrumbook_core::{
    AmendPolicy::{self, ChangeRequeues, ReduceKeeps},
    Command, InputError, Outcome, Receipt, Session,
    Side::{self, Buy, Sell},
    SnapshotError,
};

const ID: u64 = 7;
fn prefix(policy: AmendPolicy, cut: usize) -> Session {
    let mut s = Session::identified(ID, policy);
    for (seq, id, cmd) in support::inputs().take(cut) {
        s.process(seq, seq * 10, id, cmd).unwrap();
    }
    s
}

// Compare public state separately from the encoder. A field missing from
// both byte strings must not hide a changed priority or a missing receipt.
fn same_state(a: &Session, b: &Session) {
    assert_eq!(a.session_id(), b.session_id());
    assert_eq!(a.policy(), b.policy());
    assert_eq!(a.watermark(), b.watermark());
    assert_eq!(a.time_us(), b.time_us());
    assert_eq!(a.book().active_ids(), b.book().active_ids());
    for side in [Buy, Sell] {
        assert!(a.book().prices(side).eq(b.book().prices(side)));
        for price in a.book().prices(side) {
            assert!(
                a.book().queue(side, price).eq(b.book().queue(side, price)),
                "queue changed after input {} at {side:?} {price}",
                a.watermark()
            );
        }
    }
    for id in [40, 30, 20, 50] {
        assert_eq!(a.status(id), b.status(id));
        assert_eq!(a.amendments(id), b.amendments(id));
    }
    for id in [1, 2, 3, 4, 6, 99] {
        assert_eq!(a.result(id), b.result(id), "receipt command={id}");
    }
    assert_eq!(a.snapshot(), b.snapshot());
}

fn deliver(a: &mut Session, b: &mut Session, id: u64, cmd: Command) -> Receipt {
    let seq = a.watermark() + 1;
    let expected = a.process(seq, seq * 10, id, cmd).unwrap();
    let got = b.process(seq, seq * 10, id, cmd).unwrap();
    assert_eq!(expected, got);
    assert_eq!(expected.new_trades(), got.new_trades());
    assert_eq!(expected.newly_cancelled(), got.newly_cancelled());
    assert_eq!(expected.new_amendment(), got.new_amendment());
    same_state(a, b);
    got
}

#[test]
fn every_cut_preserves_receipts_queues_and_suffix_effects() {
    for policy in [ReduceKeeps, ChangeRequeues] {
        for cut in 0..=6 {
            let mut continuous = prefix(policy, cut);
            let bytes = continuous.snapshot();
            let mut resumed = Session::from_snapshot(&bytes, ID, policy).unwrap();
            same_state(&continuous, &resumed);
            for (_, id, cmd) in support::inputs().skip(cut) {
                deliver(&mut continuous, &mut resumed, id, cmd);
            }
            let maker = if policy == ReduceKeeps { 40 } else { 30 };
            assert_eq!(resumed.result(6).unwrap().trades[0].maker, maker);
            let retry = deliver(
                &mut continuous,
                &mut resumed,
                4,
                Command::AmendRemaining {
                    order_id: 40,
                    remaining: 4,
                },
            );
            assert!(retry.replayed && retry.new_amendment().is_none());
            assert_eq!(retry.result.remaining, 4);
            assert_eq!(
                resumed.status(40).unwrap().remaining(),
                if maker == 40 { 3 } else { 4 }
            );
            let (_, id, buy) = support::inputs().nth(2).unwrap();
            let fill = deliver(&mut continuous, &mut resumed, id, buy);
            assert!(fill.replayed && fill.new_trades().is_empty());
            assert_eq!(fill.result.trades[0].quantity, 4);
        }
    }
}

#[test]
fn independent_probes_check_indexes_history_and_terminal_identity() {
    for policy in [ReduceKeeps, ChangeRequeues] {
        for cut in 0..=6 {
            let s = prefix(policy, cut);
            let bytes = s.snapshot();
            let probe = |id, cmd| {
                let mut original = prefix(policy, cut);
                let mut restored = Session::from_snapshot(&bytes, ID, policy).unwrap();
                deliver(&mut original, &mut restored, id, cmd)
            };
            for order_id in s.book().active_ids() {
                let r = probe(99, Command::Cancel { order_id });
                assert_eq!(r.newly_cancelled(), s.status(order_id).unwrap().remaining());
            }
            for (_, id, cmd) in support::inputs().take(cut) {
                let retry = probe(id, cmd);
                assert!(retry.replayed && retry.new_trades().is_empty());
                if let Command::New { order_id, .. } = cmd {
                    if s.status(order_id).unwrap().remaining() == 0 {
                        assert_eq!(probe(99, cmd).result.outcome, Outcome::DuplicateOrder);
                    }
                }
            }
        }
    }
}

fn new(order_id: u64, side: Side, quantity: i64) -> Command {
    Command::New {
        order_id,
        side,
        price: 100,
        quantity,
    }
}

#[test]
fn restore_retains_rejections_conflicts_cancelled_lots_and_clock() {
    let mut s = Session::new();
    let cancel = Command::Cancel { order_id: 0 };
    for (i, (id, cmd)) in [
        (0, cancel),
        (1, new(0, Buy, 10)),
        (0, new(1, Sell, 1)),
        (2, cancel),
        (2, cancel),
    ]
    .into_iter()
    .enumerate()
    {
        s.process(i as u64 + 1, 10, id, cmd).unwrap();
    }
    let mut live = Session::new();
    live.process(1, 50, 99, new(99, Sell, 8)).unwrap();
    live.restore(&s.snapshot()).unwrap();
    assert!(live.result(99).is_none() && live.status(99).is_none());
    assert_eq!(
        live.process(5, 10, 0, cancel),
        Err(InputError::InvalidSequence)
    );
    assert_eq!(
        live.process(6, 9, 0, cancel),
        Err(InputError::TimeWentBackwards)
    );
    assert_eq!(live.snapshot(), s.snapshot());
    let r = live.process(6, 10, 0, cancel).unwrap();
    assert!(r.replayed);
    assert_eq!(r.result.outcome, Outcome::UnknownOrder);
    let r = live.process(7, 11, 2, cancel).unwrap();
    assert_eq!((r.result.cancelled, r.newly_cancelled()), (10, 0));
    assert_eq!(
        live.process(8, 11, 1, cancel).unwrap().result.outcome,
        Outcome::CommandConflict
    );
    assert_eq!(
        live.process(9, 11, 3, new(0, Buy, 8))
            .unwrap()
            .result
            .outcome,
        Outcome::DuplicateOrder
    );
}

#[test]
fn wide_counters_and_extreme_ids_round_trip() {
    let mut s = Session::identified(u64::MAX, ReduceKeeps);
    let increase = Command::AmendRemaining {
        order_id: u64::MAX,
        remaining: i64::MAX,
    };
    let q = i64::MAX - 1;
    for (i, cmd) in [
        new(u64::MAX, Buy, i64::MAX),
        new(1, Sell, q),
        increase,
        new(2, Sell, q),
        increase,
    ]
    .into_iter()
    .enumerate()
    {
        s.process(i as u64 + 1, u64::MAX, u64::MAX - i as u64, cmd)
            .unwrap();
    }
    let restored = Session::from_snapshot(&s.snapshot(), u64::MAX, ReduceKeeps).unwrap();
    let order = restored.status(u64::MAX).unwrap();
    assert_eq!(order.increased, 2 * i128::from(q));
    assert_eq!(order.filled, order.increased);
    assert_eq!(order.remaining(), i64::MAX);
    assert_eq!(restored.time_us(), u64::MAX);
}

#[test]
fn file_fixture_is_stable_and_corrupt_state_cannot_replace_live_orders() {
    let sample = include_bytes!("fixtures/requeue-v1.fb");
    assert_eq!(prefix(ChangeRequeues, 4).snapshot(), sample);
    let mut s = prefix(ChangeRequeues, 2);
    let before = s.snapshot();
    let mut bad = sample.to_vec();
    bad[0] ^= 1;
    assert_eq!(s.restore(&bad), Err(SnapshotError::ChecksumMismatch));
    // Swap the peers and supply the correct CRC for the altered bytes.
    let swapped = std::str::from_utf8(sample).unwrap().replace(
        "Q S 100 30 8\nQ S 100 40 4\nCRC 2517cb5e",
        "Q S 100 40 4\nQ S 100 30 8\nCRC 9f59fbc2",
    );
    assert_eq!(
        s.restore(swapped.as_bytes()),
        Err(SnapshotError::InconsistentState)
    );
    assert_eq!(s.snapshot(), before);
    s.restore(sample).unwrap();
    same_state(&prefix(ChangeRequeues, 4), &s);
}

#[test]
fn rejected_bytes_never_replace_the_live_session() {
    let bytes = prefix(ChangeRequeues, 4).snapshot();
    let mut live = prefix(ChangeRequeues, 2);
    let before = live.snapshot();
    for n in 0..bytes.len() {
        assert!(live.restore(&bytes[..n]).is_err());
    }
    for i in 0..bytes.len() {
        let mut broken = bytes.clone();
        broken[i] ^= 1;
        assert!(live.restore(&broken).is_err());
    }
    assert!(live.restore(&[bytes.as_slice(), b"\n"].concat()).is_err());
    assert_eq!(
        live.restore(&Session::identified(8, ChangeRequeues).snapshot()),
        Err(SnapshotError::SessionMismatch)
    );
    assert_eq!(
        live.restore(&prefix(ReduceKeeps, 4).snapshot()),
        Err(SnapshotError::PolicyMismatch)
    );
    assert_eq!(live.snapshot(), before);
    let r = live.process(3, 30, 3, new(20, Buy, 4)).unwrap();
    assert_eq!(r.new_trades()[0].maker, 40);
}
