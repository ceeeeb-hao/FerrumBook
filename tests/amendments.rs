#[path = "../examples/support/mod.rs"]
mod support;

use ferrumbook_core::{
    AmendDecision::*,
    AmendPolicy::{self, *},
    Command, OrderState, Outcome, Priority, Receipt, Session,
    Side::{self, *},
    Trade,
};

const POLICIES: [AmendPolicy; 2] = [ReduceKeeps, ChangeRequeues];

fn limit(order_id: u64, side: Side, quantity: i64) -> Command {
    Command::New {
        order_id,
        side,
        price: 100,
        quantity,
    }
}

fn amend(order_id: u64, remaining: i64) -> Command {
    Command::AmendRemaining {
        order_id,
        remaining,
    }
}

fn send(s: &mut Session, id: u64, cmd: Command) -> Receipt {
    s.process(s.watermark() + 1, 0, id, cmd).unwrap()
}

fn queue(s: &Session, side: Side) -> Vec<(u64, i64, u64)> {
    s.book()
        .queue(side, 100)
        .map(|o| {
            let status = s.status(o.id).unwrap();
            assert_eq!(o.remaining, status.remaining());
            (o.id, o.remaining, status.priority.unwrap().seq)
        })
        .collect()
}

#[test]
fn six_inputs_split_the_queue_before_the_trade() {
    let inputs: Vec<_> = support::inputs().collect();
    assert_eq!(inputs.len(), 6);
    for policy in POLICIES {
        let mut s = Session::with_policy(policy);
        let keep = policy == ReduceKeeps;
        let fourth = if keep {
            vec![(40, 4, 1), (30, 8, 2)]
        } else {
            vec![(30, 8, 2), (40, 4, 4)]
        };
        let sixth = if keep {
            vec![(40, 3, 1), (30, 8, 2)]
        } else {
            vec![(30, 7, 2), (40, 4, 4)]
        };
        let expected = [
            vec![(40, 10, 1)],
            vec![(40, 10, 1), (30, 8, 2)],
            vec![(40, 6, 1), (30, 8, 2)],
            fourth.clone(),
            fourth,
            sixth.clone(),
        ];
        for (&(seq, id, cmd), asks) in inputs.iter().zip(expected) {
            let r = s.process(seq, 0, id, cmd).unwrap();
            assert_eq!(r.result.outcome, Outcome::Accepted);
            assert_eq!(r.replayed, seq == 5);
            assert_eq!(queue(&s, Sell), asks);
            assert_eq!(s.book().best_price(Buy), None);
            let fills = match seq {
                3 => vec![Trade {
                    maker: 40,
                    taker: 20,
                    price: 100,
                    quantity: 4,
                }],
                6 => vec![Trade {
                    maker: if keep { 40 } else { 30 },
                    taker: 50,
                    price: 100,
                    quantity: 1,
                }],
                _ => vec![],
            };
            assert_eq!(r.new_trades(), fills);
            assert_eq!(r.new_amendment().is_some(), seq == 4);
            if seq == 4 {
                let change = r.new_amendment().unwrap();
                assert_eq!(
                    (change.previous_remaining, change.remaining, change.delta()),
                    (6, 4, -2)
                );
                assert_eq!(
                    change.decision,
                    if keep {
                        ReductionKept
                    } else {
                        ReductionRequeued
                    }
                );
                assert_eq!(s.status(40).unwrap().reduced, 2);
            }
            if seq == 5 {
                assert_eq!(r.result.seq, 4);
                assert_eq!(r.result.as_ref(), s.result(4).unwrap());
            }
        }
        // After the next fill a replay must not set the live remainder back to four.
        for (_, id, cmd) in [inputs[3], inputs[2]] {
            let retry = send(&mut s, id, cmd);
            assert!(retry.replayed);
            assert!(retry.new_trades().is_empty());
            assert!(retry.new_amendment().is_none());
            assert_eq!(retry.result.as_ref(), s.result(id).unwrap());
        }
        assert_eq!(queue(&s, Sell), sixth);
        assert_eq!(s.amendments(40).len(), 1);
        assert_eq!(s.status(40).unwrap().created_seq, 1);
        assert_eq!(s.status(40).unwrap().reduced, 2);
        assert_eq!(s.result(4).unwrap().remaining, 4);
        assert_eq!(s.result(3).unwrap().trades[0].quantity, 4);
    }
}

#[test]
fn increase_requeues_only_the_target_and_keeps_its_identity() {
    for policy in POLICIES {
        for side in [Buy, Sell] {
            let mut s = Session::with_policy(policy);
            for id in [8, 7, 6, 5] {
                send(&mut s, id, limit(id, side, 4));
            }
            let r = send(&mut s, 99, amend(7, 10));
            let change = r.new_amendment().unwrap();
            assert_eq!(change.decision, IncreaseRequeued);
            assert_eq!(change.delta(), 6);
            assert_eq!(
                change.previous_priority,
                Priority {
                    seq: 2,
                    command_id: 7
                }
            );
            assert_eq!(
                change.priority,
                Priority {
                    seq: 5,
                    command_id: 99
                }
            );
            assert_eq!(
                queue(&s, side),
                [(8, 4, 1), (6, 4, 3), (5, 4, 4), (7, 10, 5)]
            );
            assert!(r.new_trades().is_empty());
            assert_eq!(r.newly_cancelled(), 0);
            let cancelled = send(&mut s, 100, Command::Cancel { order_id: 7 });
            assert_eq!(cancelled.newly_cancelled(), 10);
            let status = s.status(7).unwrap();
            assert_eq!(status.state(), OrderState::Cancelled);
            assert_eq!(
                (status.quantity, status.increased, status.remaining()),
                (4, 6, 0)
            );
            assert_eq!(status.priority, Some(change.priority));
        }
    }
}

#[test]
fn singleton_requeues_have_history_but_equal_quantities_have_no_effect() {
    assert_eq!(Session::new().policy(), ReduceKeeps);
    for policy in POLICIES {
        let mut s = Session::with_policy(policy);
        send(&mut s, 80, limit(5, Buy, 3));
        send(&mut s, 60, amend(5, 8));
        assert_eq!(queue(&s, Buy), [(5, 8, 2)]);
        let same = send(&mut s, 40, amend(5, 8));
        assert_eq!(same.result.outcome, Outcome::Accepted);
        assert_eq!(same.result.amendment.as_ref().unwrap().decision, Unchanged);
        assert!(same.new_amendment().is_none());
        assert_eq!(queue(&s, Buy), [(5, 8, 2)]);
        send(&mut s, 20, amend(5, 6));
        let stamp = if policy == ReduceKeeps { 2 } else { 4 };
        assert_eq!(queue(&s, Buy), [(5, 6, stamp)]);
        let history = s.amendments(5);
        assert_eq!(
            history.iter().map(|a| a.command_id).collect::<Vec<_>>(),
            [60, 40, 20]
        );
        assert_eq!(history[2].previous_priority, history[0].priority);
        assert_eq!(history[2].priority.seq, stamp);
        assert!(s.amendments(6).is_empty());
    }
}

#[test]
fn rejection_and_conflict_cannot_change_priority_or_overwrite_history() {
    for policy in POLICIES {
        let mut s = Session::with_policy(policy);
        send(&mut s, 1, limit(10, Sell, 5));
        send(&mut s, 2, limit(11, Sell, 3));
        let before = *s.status(10).unwrap();
        for (id, target) in [(3, 0), (4, -1), (5, i64::MIN)] {
            let r = send(&mut s, id, amend(10, target));
            assert_eq!(r.result.outcome, Outcome::InvalidRemaining);
            assert!(r.result.amendment.is_none());
        }
        assert_eq!(*s.status(10).unwrap(), before);
        assert_eq!(queue(&s, Sell), [(10, 5, 1), (11, 3, 2)]);
        let first = send(&mut s, 6, amend(10, 7));
        for cmd in [amend(10, 9), amend(11, 7), Command::Cancel { order_id: 10 }] {
            let conflict = send(&mut s, 6, cmd);
            assert_eq!(conflict.result.outcome, Outcome::CommandConflict);
            assert!(conflict.new_amendment().is_none());
        }
        let retry = send(&mut s, 6, amend(10, 7));
        assert_eq!(retry.result, first.result);
        assert!(retry.replayed);
        assert!(retry.new_amendment().is_none());
        assert_eq!(queue(&s, Sell), [(11, 3, 2), (10, 7, 6)]);
        assert_eq!(s.amendments(10).len(), 1);
    }
}

#[test]
fn closed_or_unknown_orders_cannot_be_amended() {
    for policy in POLICIES {
        let mut s = Session::with_policy(policy);
        let missing = send(&mut s, 1, amend(12, 4));
        assert_eq!(missing.result.outcome, Outcome::UnknownOrder);
        send(&mut s, 2, limit(12, Buy, 3));
        let retry = send(&mut s, 1, amend(12, 4));
        assert!(retry.replayed);
        assert_eq!(retry.result, missing.result);
        send(&mut s, 3, limit(13, Sell, 2));
        send(&mut s, 4, Command::Cancel { order_id: 12 });
        assert_eq!(
            send(&mut s, 5, amend(12, 1)).result.outcome,
            Outcome::AlreadyCancelled
        );
        assert_eq!(
            send(&mut s, 6, amend(13, 1)).result.outcome,
            Outcome::AlreadyFilled
        );
        assert_eq!(s.status(13).unwrap().priority, None);
        assert!(s.amendments(12).is_empty());
        assert!(queue(&s, Buy).is_empty());
        assert!(queue(&s, Sell).is_empty());
    }
}

#[test]
fn cumulative_lots_can_exceed_the_single_order_limit() {
    let mut s = Session::new();
    let max = i64::MAX;
    send(&mut s, 1, limit(1, Buy, max));
    send(&mut s, 2, limit(2, Sell, max - 1));
    send(&mut s, 3, amend(1, max));
    send(&mut s, 4, amend(1, 1));
    send(&mut s, 5, amend(1, max));
    send(&mut s, 6, limit(3, Sell, max));
    let order = s.status(1).unwrap();
    assert_eq!(order.state(), OrderState::Filled);
    assert_eq!(order.increased, 2 * i128::from(max - 1));
    assert_eq!(order.filled, 2 * i128::from(max) - 1);
    assert_eq!(order.remaining(), 0);
    assert_eq!(
        i128::from(order.quantity) + order.increased,
        order.filled + order.reduced
    );
}
