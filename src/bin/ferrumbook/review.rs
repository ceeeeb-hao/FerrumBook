use crate::scenario::Input;
use ferrumbook_core::{AmendDecision, AmendPolicy, Command, Receipt, Session, Side, Trade};
use std::collections::{BTreeMap, BTreeSet};

pub const POLICIES: [AmendPolicy; 2] = [AmendPolicy::ReduceKeeps, AmendPolicy::ChangeRequeues];

// The observer only receives immutable, post-command state. An empty
// observer runs the same commands without allocating a queue trace.
pub fn replay(
    inputs: &[Input],
    policy: AmendPolicy,
    mut observe: impl FnMut(&Session, &Receipt),
) -> Session {
    let mut session = Session::with_policy(policy);
    for input in inputs {
        let receipt = session
            .process(input.seq, 0, input.id, input.command)
            .expect("scenario parser validated contiguous sequences");
        observe(&session, &receipt);
    }
    session
}

#[derive(Debug, PartialEq, Eq)]
pub struct Slot {
    pub id: u64,
    pub price: i64,
    pub side: Side,
    pub lots: i64,
    pub priority: u64,
    pub command_id: u64,
}

pub struct View {
    pub queue: Vec<Slot>,
    pub receipt: Receipt,
}

pub struct Frame {
    pub input: Input,
    pub a: View,
    pub b: View,
    pub affected: BTreeSet<u64>,
}

impl Frame {
    pub fn touches(&self, id: u64) -> bool {
        self.affected.contains(&id)
    }

    fn different_queue(&self) -> bool {
        // A requeue at an empty tail can change the stamp alone.
        let key = |s: &Slot| (s.side, s.price, s.id, s.lots);
        self.a
            .queue
            .iter()
            .map(key)
            .ne(self.b.queue.iter().map(key))
    }

    fn policy_split(&self) -> bool {
        matches!((self.a.receipt.new_amendment(), self.b.receipt.new_amendment()),
            (Some(x),Some(y)) if x.decision==AmendDecision::ReductionKept
              && y.decision==AmendDecision::ReductionRequeued
              && x.previous_remaining==y.previous_remaining && x.remaining==y.remaining)
    }
}

fn trace(inputs: &[Input], policy: AmendPolicy) -> Vec<View> {
    // Only submitted prices can be live. No changes to the core's hot path.
    let prices: BTreeSet<_> = inputs
        .iter()
        .filter_map(|i| match i.command {
            Command::New { price, .. } => Some(price),
            _ => None,
        })
        .collect();
    let mut views = Vec::new();
    replay(inputs, policy, |s, r| {
        let mut queue = Vec::new();
        let levels = prices
            .iter()
            .rev()
            .map(|p| (Side::Buy, *p))
            .chain(prices.iter().map(|p| (Side::Sell, *p)));
        for (side, price) in levels {
            for order in s.book().queue(side, price) {
                let priority = s.status(order.id).unwrap().priority.unwrap();
                queue.push(Slot {
                    id: order.id,
                    price,
                    side,
                    lots: order.remaining,
                    priority: priority.seq,
                    command_id: priority.command_id,
                });
            }
        }
        views.push(View {
            queue,
            receipt: r.clone(),
        });
    });
    views
}

pub struct Review {
    pub frames: Vec<Frame>,
    pub state: Option<u64>,
    pub queue: Option<u64>,
    pub trade: Option<u64>,
    pub verdict: &'static str,
}

impl Review {
    pub fn run(inputs: &[Input]) -> Self {
        let [a, b] = POLICIES.map(|p| trace(inputs, p));
        // A passive order can move forward without trading or submitting a
        // command. Include changes to its same-level rank in its timeline.
        let mut ranks = [BTreeMap::new(), BTreeMap::new()];
        let frames: Vec<_> = inputs
            .iter()
            .zip(a)
            .zip(b)
            .map(|((&input, a), b)| {
                let mut affected = BTreeSet::from([input.order()]);
                for (previous, view) in ranks.iter_mut().zip([&a, &b]) {
                    affected.extend(view.receipt.new_trades().iter().map(|t| t.maker));
                    let mut level = None;
                    let mut rank = 0;
                    for slot in &view.queue {
                        let key = Some((slot.side, slot.price));
                        if level != key {
                            rank = 0;
                            level = key;
                        }
                        if previous.insert(slot.id, rank) != Some(rank) {
                            affected.insert(slot.id);
                        }
                        rank += 1;
                    }
                }
                Frame {
                    input,
                    a,
                    b,
                    affected,
                }
            })
            .collect();
        let first = |predicate: fn(&Frame) -> bool| {
            frames.iter().find(|f| predicate(f)).map(|f| f.input.seq)
        };
        let state = first(|f| f.a.queue != f.b.queue);
        let queue = first(Frame::different_queue);
        let trade = first(|f| f.a.receipt.new_trades() != f.b.receipt.new_trades());
        // Attribute only the first split. Later differences may be consequences,
        // but this two-policy comparison cannot independently prove causality.
        let verdict = match queue.or(state) {
            Some(seq)
                if frames[seq as usize - 1].policy_split() && trade.is_none_or(|t| t > seq) =>
            {
                "policy_difference"
            }
            None if trade.is_none() => "no_observed_difference",
            _ => "investigate",
        };
        Self {
            frames,
            state,
            queue,
            trade,
            verdict,
        }
    }
}

pub struct Probe {
    pub after: u64,
    pub cap: i64,
    pub price: Option<i64>,
    pub quantity: Option<i64>,
    pub synthetic_id: u64,
    pub fills: [Vec<Trade>; 2],
    pub verdict: &'static str,
}

impl Probe {
    pub fn run(inputs: &[Input], after: u64, cap: i64) -> Self {
        // Rebuild the prefix in isolation. Even IDs appearing only in the
        // recorded suffix are reserved, including unsuccessful submissions.
        let books = POLICIES.map(|p| replay(&inputs[..after as usize], p, |_, _| {}));
        let used: BTreeSet<_> = inputs.iter().flat_map(|i| [i.id, i.order()]).collect();
        let id = (1..).find(|v| !used.contains(v)).unwrap();
        let mut result = Self {
            after,
            cap,
            synthetic_id: id,
            price: None,
            quantity: None,
            fills: Default::default(),
            verdict: "no_common_best_ask",
        };
        let Some(price) = books[0].book().best_price(Side::Sell) else {
            return result;
        };
        if books[1].book().best_price(Side::Sell) != Some(price) {
            return result;
        }
        result.price = Some(price);

        // Each maker occupies one contiguous run at this price. Equal IDs
        // cover the shorter run. Unequal lengths force a new maker or no
        // fill on the next lot. Never expand a large quantity into units.
        let mut common = 0;
        for (x, y) in books[0]
            .book()
            .queue(Side::Sell, price)
            .zip(books[1].book().queue(Side::Sell, price))
        {
            if x.id != y.id {
                break;
            }
            common += x.remaining.min(y.remaining).min(cap - common);
            if common == cap || x.remaining != y.remaining {
                break;
            }
        }
        let quantity = if common == cap { cap } else { common + 1 };
        result.quantity = Some(quantity);
        let cmd = Command::New {
            order_id: id,
            side: Side::Buy,
            price,
            quantity,
        };
        result.fills = books.map(|mut book| {
            let r = book.process(after + 1, 0, id, cmd).unwrap();
            r.new_trades().to_vec()
        });
        result.verdict = if result.fills[0] != result.fills[1] {
            "minimum_witness"
        } else {
            "no_difference_within_bound"
        };
        result
    }
}
