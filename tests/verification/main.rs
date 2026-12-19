//! Independent, bounded verification of both same-price policies.
mod check;
mod generate;
mod model;

use check::{compare, Input};
use ferrumbook_core::{
    AmendPolicy::{self, *},
    Command, Outcome,
    Side::{self, *},
};

const POLICIES: [AmendPolicy; 2] = [ReduceKeeps, ChangeRequeues];

fn new(id: u64, side: Side, price: i64, quantity: i64) -> Command {
    Command::New {
        order_id: id,
        side,
        price,
        quantity,
    }
}
fn amend(id: u64, remaining: i64) -> Command {
    Command::AmendRemaining {
        order_id: id,
        remaining,
    }
}
fn cancel(id: u64) -> Command {
    Command::Cancel { order_id: id }
}

// Literal inputs and expected values are intentionally separate from both
// the CLI fixture reader and the model. Keep the first six rows frozen.
const SIX: [Input; 6] = [
    (
        1,
        Command::New {
            order_id: 40,
            side: Sell,
            price: 100,
            quantity: 10,
        },
    ),
    (
        2,
        Command::New {
            order_id: 30,
            side: Sell,
            price: 100,
            quantity: 8,
        },
    ),
    (
        3,
        Command::New {
            order_id: 20,
            side: Buy,
            price: 100,
            quantity: 4,
        },
    ),
    (
        4,
        Command::AmendRemaining {
            order_id: 40,
            remaining: 4,
        },
    ),
    (
        4,
        Command::AmendRemaining {
            order_id: 40,
            remaining: 4,
        },
    ),
    (
        6,
        Command::New {
            order_id: 50,
            side: Buy,
            price: 100,
            quantity: 1,
        },
    ),
];

#[test]
fn six_and_late_retries() {
    let mut rows = SIX.to_vec();
    rows.extend([SIX[3], SIX[2]]);
    for policy in POLICIES {
        let m = compare("six", policy, &rows);
        let (maker, asks) = match policy {
            ReduceKeeps => (40, [(40, 3), (30, 8)]),
            ChangeRequeues => (30, [(30, 7), (40, 4)]),
        };
        assert_eq!(m.queue(Sell, 100), asks);
        assert_eq!(m.history[&6].1.fills[0].maker, maker);
        assert_eq!(m.orders[&40].reduced, 2);
        assert_eq!(m.history.len(), 5);
    }
}

#[test]
fn deep_queue_and_multi_maker_trade() {
    let rows = [
        (1, new(90, Sell, 100, 5)),
        (2, new(40, Sell, 100, 10)),
        (3, new(30, Sell, 100, 8)),
        (4, amend(40, 4)),
        (4, amend(40, 4)),
        (6, new(50, Buy, 100, 6)),
    ];
    for policy in POLICIES {
        let m = compare("deep", policy, &rows);
        let fills: Vec<_> = m.history[&6]
            .1
            .fills
            .iter()
            .map(|t| (t.maker, t.quantity))
            .collect();
        let second = if policy == ReduceKeeps { 40 } else { 30 };
        assert_eq!(fills, [(90, 5), (second, 1)]);
    }
}

#[test]
fn top_up_cancel_conflict_and_rejection() {
    let rows = [
        (1, cancel(70)),
        (2, new(70, Buy, 100, 3)),
        (1, cancel(70)),
        (3, new(60, Buy, 100, 4)),
        (4, amend(70, 9)),
        (4, amend(70, 2)),
        (4, amend(70, 9)),
        (5, new(80, Sell, 99, 5)),
        (6, cancel(70)),
        (6, cancel(70)),
        (7, cancel(70)),
        (8, new(70, Sell, 100, 1)),
    ];
    for policy in POLICIES {
        let m = compare("top-up", policy, &rows);
        assert_eq!(m.history[&1].1.outcome, Outcome::UnknownOrder);
        assert_eq!(m.history[&4].1.remaining, 9);
        assert_eq!(m.history[&7].1.outcome, Outcome::AlreadyCancelled);
        assert_eq!(m.history[&8].1.outcome, Outcome::DuplicateOrder);
        let order = &m.orders[&70];
        assert_eq!((order.increased, order.filled, order.cancelled), (6, 1, 8));
        assert!(m.live.is_empty());
    }
}

#[test]
fn integer_limits_and_terminal_ids() {
    let max = i64::MAX;
    let rows = [
        (u64::MAX, new(0, Sell, max, max)),
        (1, new(1, Buy, max, max - 1)),
        (2, amend(0, max)),
        (3, new(u64::MAX, Buy, max, max)),
        (4, amend(0, 3)),
        (5, new(0, Buy, 1, 1)),
        (6, new(7, Buy, i64::MIN, 1)),
        (7, new(7, Sell, 1, 1)),
        (8, amend(7, i64::MIN)),
    ];
    for policy in POLICIES {
        let m = compare("limits", policy, &rows);
        assert_eq!(m.orders[&0].filled, 2 * i128::from(max) - 1);
        assert_eq!(m.queue(Sell, 1), [(7, 1)]);
    }
}
