//! Test-only specification. Only input and value types cross the boundary.
//! No Session, OrderBook, priority comparator or production receipt helpers.
use ferrumbook_core::{
    AmendDecision, AmendPolicy, Amendment, Command, Outcome, Priority, Side, Trade,
};
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Order {
    pub side: Side,
    pub price: i64,
    pub original: i64,
    pub created: u64,
    pub left: i64,
    pub filled: i128,
    pub increased: i128,
    pub reduced: i128,
    pub cancelled: i64,
    pub priority: Option<Priority>,
}

#[derive(Clone, Debug)]
pub struct Decision {
    pub source: u64,
    pub outcome: Outcome,
    pub fills: Vec<Trade>,
    pub remaining: i64,
    pub cancelled: i64,
    pub amendment: Option<Amendment>,
}

impl Decision {
    fn new(source: u64, outcome: Outcome) -> Self {
        Self {
            source,
            outcome,
            fills: vec![],
            remaining: 0,
            cancelled: 0,
            amendment: None,
        }
    }
}

pub struct Model {
    policy: AmendPolicy,
    // This is one list for both sides and all prices. A partial fill edits
    // only the explicit balance. A requeue physically moves the ID to the end.
    pub live: Vec<u64>,
    pub orders: BTreeMap<u64, Order>,
    pub history: BTreeMap<u64, (Command, Decision)>,
}

impl Model {
    pub fn new(policy: AmendPolicy) -> Self {
        Self {
            policy,
            live: vec![],
            orders: BTreeMap::new(),
            history: BTreeMap::new(),
        }
    }

    // First equal-price candidate wins by construction. Priority stamps
    // are recorded for comparison but never used to choose the counterparty.
    fn best(&self, side: Side) -> Option<u64> {
        let mut best = None;
        for &id in &self.live {
            let order = &self.orders[&id];
            if order.side != side {
                continue;
            }
            if best.is_none_or(|old| match side {
                Side::Sell => order.price < self.orders[&old].price,
                Side::Buy => order.price > self.orders[&old].price,
            }) {
                best = Some(id);
            }
        }
        best
    }

    pub fn best_price(&self, side: Side) -> Option<i64> {
        self.best(side).map(|id| self.orders[&id].price)
    }

    pub fn queue(&self, side: Side, price: i64) -> Vec<(u64, i64)> {
        self.live
            .iter()
            .filter_map(|&id| {
                let order = &self.orders[&id];
                (order.side == side && order.price == price).then_some((id, order.left))
            })
            .collect()
    }

    pub fn deliver(&mut self, seq: u64, id: u64, command: Command) -> Decision {
        if let Some((first, answer)) = self.history.get(&id) {
            return if *first == command {
                answer.clone()
            } else {
                Decision::new(seq, Outcome::CommandConflict)
            };
        }
        let stamp = Priority {
            seq,
            command_id: id,
        };
        let answer = match command {
            Command::New {
                order_id,
                side,
                price,
                quantity,
            } => self.submit(stamp, order_id, side, price, quantity, false),
            Command::Ioc {
                order_id,
                side,
                price,
                quantity,
            } => self.submit(stamp, order_id, side, price, quantity, true),
            Command::Cancel { order_id } => self.change(stamp, order_id, None),
            Command::AmendRemaining {
                order_id,
                remaining,
            } => self.change(stamp, order_id, Some(remaining)),
        };
        self.history.insert(id, (command, answer.clone()));
        answer
    }

    fn submit(
        &mut self,
        stamp: Priority,
        id: u64,
        side: Side,
        price: i64,
        lots: i64,
        ioc: bool,
    ) -> Decision {
        if lots < 1 || price < 1 {
            return Decision::new(stamp.seq, Outcome::InvalidOrder);
        }
        if self.orders.contains_key(&id) {
            return Decision::new(stamp.seq, Outcome::DuplicateOrder);
        }
        let mut incoming = Order {
            side,
            price,
            original: lots,
            created: stamp.seq,
            left: lots,
            filled: 0,
            increased: 0,
            reduced: 0,
            cancelled: 0,
            priority: None,
        };
        let opposite = match side {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        };
        let mut answer = Decision::new(stamp.seq, Outcome::Accepted);
        while incoming.left > 0 {
            let Some(maker) = self.best(opposite) else {
                break;
            };
            let resting = self.orders.get_mut(&maker).unwrap();
            let crosses = match side {
                Side::Buy => price >= resting.price,
                Side::Sell => price <= resting.price,
            };
            if !crosses {
                break;
            }
            let quantity = resting.left.min(incoming.left);
            for order in [&mut incoming, &mut *resting] {
                order.left -= quantity;
                order.filled += i128::from(quantity);
            }
            answer.fills.push(Trade {
                maker,
                taker: id,
                price: resting.price,
                quantity,
            });
            if resting.left == 0 {
                self.live.retain(|&x| x != maker)
            }
        }
        if ioc {
            incoming.cancelled = incoming.left;
            answer.cancelled = incoming.left;
            incoming.left = 0;
        } else if incoming.left > 0 {
            self.live.push(id);
            incoming.priority = Some(stamp);
        }
        answer.remaining = incoming.left;
        self.orders.insert(id, incoming);
        answer
    }

    fn change(&mut self, stamp: Priority, id: u64, target: Option<i64>) -> Decision {
        if target.is_some_and(|n| n < 1) {
            return Decision::new(stamp.seq, Outcome::InvalidRemaining);
        }
        let Some(order) = self.orders.get_mut(&id) else {
            return Decision::new(stamp.seq, Outcome::UnknownOrder);
        };
        if order.left == 0 {
            return Decision::new(
                stamp.seq,
                if order.cancelled > 0 {
                    Outcome::AlreadyCancelled
                } else {
                    Outcome::AlreadyFilled
                },
            );
        }
        let mut answer = Decision::new(stamp.seq, Outcome::Accepted);
        let Some(lots) = target else {
            order.cancelled = order.left;
            answer.cancelled = order.left;
            order.left = 0;
            self.live.retain(|&x| x != id);
            return answer;
        };

        let before = order.left;
        let prior = order.priority.unwrap();
        // Decide the list operation independently of the diagnostic label.
        let keep = lots == before || (self.policy == AmendPolicy::ReduceKeeps && lots < before);
        if !keep {
            self.live.retain(|&x| x != id);
            self.live.push(id);
            order.priority = Some(stamp);
        }
        let decision = match i128::from(lots) - i128::from(before) {
            0 => AmendDecision::Unchanged,
            added if added > 0 => {
                order.increased += added;
                AmendDecision::IncreaseRequeued
            }
            removed => {
                order.reduced -= removed;
                if keep {
                    AmendDecision::ReductionKept
                } else {
                    AmendDecision::ReductionRequeued
                }
            }
        };
        order.left = lots;
        answer.remaining = lots;
        answer.amendment = Some(Amendment {
            seq: stamp.seq,
            command_id: stamp.command_id,
            order_id: id,
            previous_remaining: before,
            remaining: lots,
            previous_priority: prior,
            priority: order.priority.unwrap(),
            decision,
        });
        answer
    }
}
