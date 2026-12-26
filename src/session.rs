use crate::{AmendDecision, AmendPolicy, Amendment, OrderBook, Priority, Side, Trade};
use std::{collections::HashMap, fmt, sync::Arc};

pub(crate) mod snapshot;

/// Business identity excludes the delivery sequence and logical time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New {
        order_id: u64,
        side: Side,
        price: i64,
        quantity: i64,
    },
    /// Limit immediate-or-cancel. Even an unfilled accepted order is terminal.
    Ioc {
        order_id: u64,
        side: Side,
        price: i64,
        quantity: i64,
    },
    Cancel {
        order_id: u64,
    },
    /// Set positive unfilled lots without changing the order ID, side or price.
    AmendRemaining {
        order_id: u64,
        remaining: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderState {
    Open,
    PartiallyFilled,
    Filled,
    Cancelled,
}

/// Cumulative quantities for an accepted order, retained even after closure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderStatus {
    pub order_id: u64,
    pub side: Side,
    pub price: i64,
    /// Original submitted quantity, unchanged by amendments.
    pub quantity: i64,
    pub created_seq: u64,
    /// None if the order never rested, including every limit IOC.
    pub priority: Option<Priority>,
    pub increased: i128,
    pub reduced: i128,
    pub filled: i128,
    pub cancelled: i64,
}

impl OrderStatus {
    pub fn remaining(&self) -> i64 {
        // Repeated fills and top-ups may exceed i64 in aggregate. Each
        // input adds at most i64::MAX lots and there are at most u64::MAX
        // inputs, so the cumulative quantities fit in i128.
        let lots = i128::from(self.quantity) + self.increased
            - self.reduced
            - self.filled
            - i128::from(self.cancelled);
        i64::try_from(lots).expect("remaining lots fit the order book")
    }

    pub fn state(&self) -> OrderState {
        if self.cancelled > 0 {
            OrderState::Cancelled
        } else if self.remaining() == 0 {
            OrderState::Filled
        } else if self.filled > 0 {
            OrderState::PartiallyFilled
        } else {
            OrderState::Open
        }
    }
}

/// A business decision consumes its input position, even on rejection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    InvalidOrder,
    InvalidRemaining,
    DuplicateOrder,
    UnknownOrder,
    AlreadyFilled,
    AlreadyCancelled,
    CommandConflict,
}

/// Historical decision. For retries, `seq` is the original execution position.
/// Trade identity within this session is (`seq`, zero-based trade index).
#[derive(Debug, PartialEq, Eq)]
pub struct CommandResult {
    pub seq: u64,
    pub outcome: Outcome,
    pub trades: Vec<Trade>,
    pub remaining: i64,
    pub cancelled: i64,
    /// Only accepted amendments carry a decision. Box it to keep the common
    /// new-order and cancellation records small.
    pub amendment: Option<Box<Amendment>>,
}

impl CommandResult {
    fn empty(seq: u64, outcome: Outcome) -> Self {
        Self {
            seq,
            outcome,
            trades: Vec::new(),
            remaining: 0,
            cancelled: 0,
            amendment: None,
        }
    }
}

/// A delivery and its decision. The owned receipt can outlive later calls.
/// Use [`Self::new_trades`] and [`Self::newly_cancelled`] for downstream effects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub seq: u64,
    pub command_id: u64,
    pub replayed: bool,
    pub result: Arc<CommandResult>,
}

impl Receipt {
    /// Only a first execution that changed the quantity has a new effect.
    pub fn new_amendment(&self) -> Option<&Amendment> {
        self.result
            .amendment
            .as_deref()
            .filter(|change| !self.replayed && change.decision != AmendDecision::Unchanged)
    }

    pub fn new_trades(&self) -> &[Trade] {
        if self.replayed {
            &[]
        } else {
            &self.result.trades
        }
    }

    pub fn newly_cancelled(&self) -> i64 {
        if self.replayed {
            0
        } else {
            self.result.cancelled
        }
    }
}

/// Invalid input does not advance either watermark or reserve a command ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    InvalidSequence,
    TimeWentBackwards,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidSequence => "expected consecutive input sequence starting at one",
            Self::TimeWentBackwards => "logical time must not decrease",
        })
    }
}

impl std::error::Error for InputError {}

#[doc = include_str!("../docs/session.md")]
#[derive(Debug, Default)]
pub struct Session {
    session_id: u64,
    policy: AmendPolicy,
    book: OrderBook,
    orders: HashMap<u64, OrderStatus>,
    history: HashMap<u64, (Command, Arc<CommandResult>)>,
    watermark: u64,
    time_us: u64,
}

impl Session {
    /// Start a session with [`AmendPolicy::ReduceKeeps`].
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_policy(policy: AmendPolicy) -> Self {
        Self::identified(0, policy)
    }

    /// Give this single-instrument session an application-defined snapshot namespace.
    pub fn identified(session_id: u64, policy: AmendPolicy) -> Self {
        Self {
            session_id,
            policy,
            ..Self::default()
        }
    }

    /// The default constructors use namespace zero.
    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn policy(&self) -> AmendPolicy {
        self.policy
    }

    /// Accepted amendments in input order, including no-ops but excluding
    /// retries. This on-demand query scans history without a second index.
    pub fn amendments(&self, order_id: u64) -> Vec<&Amendment> {
        let mut changes: Vec<_> = self
            .history
            .values()
            .filter_map(|(_, result)| result.amendment.as_deref())
            .filter(|change| change.order_id == order_id)
            .collect();
        changes.sort_unstable_by_key(|change| change.seq);
        changes
    }

    pub fn watermark(&self) -> u64 {
        self.watermark
    }

    /// Last consumed logical time in microseconds, initially zero.
    pub fn time_us(&self) -> u64 {
        self.time_us
    }

    /// Read-only access prevents the book and the session from drifting apart.
    pub fn book(&self) -> &OrderBook {
        &self.book
    }

    pub fn status(&self, order_id: u64) -> Option<&OrderStatus> {
        self.orders.get(&order_id)
    }

    /// Original result, including rejected commands. Conflicts never replace it.
    pub fn result(&self, command_id: u64) -> Option<&CommandResult> {
        self.history
            .get(&command_id)
            .map(|(_, result)| result.as_ref())
    }

    /// Process one input. Supply a fresh consecutive sequence even on retries.
    ///
    /// # Errors
    /// Rejects gaps, repeated sequences and decreasing logical time before
    /// looking up a command. Business rejections are returned in the receipt.
    pub fn process(
        &mut self,
        seq: u64,
        time_us: u64,
        command_id: u64,
        command: Command,
    ) -> Result<Receipt, InputError> {
        if self.watermark.checked_add(1) != Some(seq) {
            return Err(InputError::InvalidSequence);
        }
        if time_us < self.time_us {
            return Err(InputError::TimeWentBackwards);
        }

        // Resolve identity before checking current order state. A successful
        // cancel can be retried after the order has left the book.
        let (result, replayed) = match self.history.get(&command_id) {
            Some((original, result)) if *original == command => (Arc::clone(result), true),
            Some(_) => (
                Arc::new(CommandResult::empty(seq, Outcome::CommandConflict)),
                false,
            ),
            None => {
                let result = Arc::new(self.apply(seq, command_id, command));
                self.history
                    .insert(command_id, (command, Arc::clone(&result)));
                (result, false)
            }
        };
        self.watermark = seq;
        self.time_us = time_us;
        Ok(Receipt {
            seq,
            command_id,
            replayed,
            result,
        })
    }

    fn apply(&mut self, seq: u64, command_id: u64, command: Command) -> CommandResult {
        match command {
            Command::AmendRemaining {
                order_id,
                remaining,
            } => self.amend(seq, command_id, order_id, remaining),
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
                if crate::validate_limit(price, quantity).is_err() {
                    return CommandResult::empty(seq, Outcome::InvalidOrder);
                }
                // The low-level book forgets closed IDs. Check the entire
                // session before a marketable duplicate can consume liquidity.
                if self.orders.contains_key(&order_id) {
                    return CommandResult::empty(seq, Outcome::DuplicateOrder);
                }
                let (trades, remaining, cancelled) = if matches!(command, Command::Ioc { .. }) {
                    let r = self
                        .book
                        .submit_ioc(order_id, side, price, quantity)
                        .expect("validated order with a fresh ID");
                    (r.trades, 0, r.cancelled)
                } else {
                    let r = self
                        .book
                        .submit(order_id, side, price, quantity)
                        .expect("validated order with a fresh ID");
                    (r.trades, r.remaining, 0)
                };
                for trade in &trades {
                    let maker = self
                        .orders
                        .get_mut(&trade.maker)
                        .expect("resting maker is tracked");
                    debug_assert!(trade.quantity <= maker.remaining());
                    maker.filled += i128::from(trade.quantity);
                }
                self.orders.insert(
                    order_id,
                    OrderStatus {
                        order_id,
                        side,
                        price,
                        quantity,
                        created_seq: seq,
                        priority: (remaining > 0).then_some(Priority { seq, command_id }),
                        increased: 0,
                        reduced: 0,
                        filled: i128::from(quantity - remaining - cancelled),
                        cancelled,
                    },
                );
                CommandResult {
                    trades,
                    remaining,
                    cancelled,
                    ..CommandResult::empty(seq, Outcome::Accepted)
                }
            }
            Command::Cancel { order_id } => {
                let order = match Self::active_order(&mut self.orders, order_id) {
                    Ok(order) => order,
                    Err(reason) => return CommandResult::empty(seq, reason),
                };
                let cancelled = self.book.cancel(order_id).expect("open order is resting");
                debug_assert_eq!(cancelled, order.remaining());
                order.cancelled = cancelled;
                CommandResult {
                    cancelled,
                    ..CommandResult::empty(seq, Outcome::Accepted)
                }
            }
        }
    }

    fn active_order(
        orders: &mut HashMap<u64, OrderStatus>,
        order_id: u64,
    ) -> Result<&mut OrderStatus, Outcome> {
        let order = orders.get_mut(&order_id).ok_or(Outcome::UnknownOrder)?;
        match order.state() {
            OrderState::Filled => Err(Outcome::AlreadyFilled),
            OrderState::Cancelled => Err(Outcome::AlreadyCancelled),
            OrderState::Open | OrderState::PartiallyFilled => Ok(order),
        }
    }

    fn amend(&mut self, seq: u64, command_id: u64, order_id: u64, remaining: i64) -> CommandResult {
        if remaining <= 0 {
            return CommandResult::empty(seq, Outcome::InvalidRemaining);
        }
        let order = match Self::active_order(&mut self.orders, order_id) {
            Ok(order) => order,
            Err(reason) => return CommandResult::empty(seq, reason),
        };
        let previous_remaining = order.remaining();
        let previous_priority = order.priority.expect("active order has priority");
        let decision = self.policy.decide(previous_remaining, remaining);
        // A lone order or an order already at the tail still acquires a
        // fresh priority stamp on requeue, even if its index cannot change.
        let priority = if decision.requeues() {
            Priority { seq, command_id }
        } else {
            previous_priority
        };
        let change = Amendment {
            seq,
            command_id,
            order_id,
            previous_remaining,
            remaining,
            previous_priority,
            priority,
            decision,
        };
        if decision != AmendDecision::Unchanged {
            let delta = i128::from(change.delta());
            self.book.amend(&change);
            order.increased += delta.max(0);
            order.reduced += (-delta).max(0);
            order.priority = Some(priority);
            debug_assert_eq!(order.remaining(), remaining);
        }
        CommandResult {
            remaining,
            amendment: Some(Box::new(change)),
            ..CommandResult::empty(seq, Outcome::Accepted)
        }
    }
}
