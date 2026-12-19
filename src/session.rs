use crate::{OrderBook, Side, Trade};
use std::{collections::HashMap, fmt, sync::Arc};

/// Business identity excludes the delivery sequence and logical time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New {
        order_id: u64,
        side: Side,
        price: i64,
        quantity: i64,
    },
    Cancel {
        order_id: u64,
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
    pub quantity: i64,
    pub filled: i64,
    pub cancelled: i64,
}

impl OrderStatus {
    pub fn remaining(&self) -> i64 {
        self.quantity - self.filled - self.cancelled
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
}

impl CommandResult {
    fn empty(seq: u64, outcome: Outcome) -> Self {
        Self {
            seq,
            outcome,
            trades: Vec::new(),
            remaining: 0,
            cancelled: 0,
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
    book: OrderBook,
    orders: HashMap<u64, OrderStatus>,
    history: HashMap<u64, (Command, Arc<CommandResult>)>,
    watermark: u64,
    time_us: u64,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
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
                let result = Arc::new(self.apply(seq, command));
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

    fn apply(&mut self, seq: u64, command: Command) -> CommandResult {
        match command {
            Command::New {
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
                let execution = self
                    .book
                    .submit(order_id, side, price, quantity)
                    .expect("validated order with a fresh ID");
                for trade in &execution.trades {
                    let maker = self
                        .orders
                        .get_mut(&trade.maker)
                        .expect("resting maker is tracked");
                    debug_assert!(trade.quantity <= maker.remaining());
                    maker.filled += trade.quantity;
                }
                self.orders.insert(
                    order_id,
                    OrderStatus {
                        order_id,
                        side,
                        price,
                        quantity,
                        filled: quantity - execution.remaining,
                        cancelled: 0,
                    },
                );
                CommandResult {
                    seq,
                    outcome: Outcome::Accepted,
                    trades: execution.trades,
                    remaining: execution.remaining,
                    cancelled: 0,
                }
            }
            Command::Cancel { order_id } => {
                let Some(order) = self.orders.get_mut(&order_id) else {
                    return CommandResult::empty(seq, Outcome::UnknownOrder);
                };
                match order.state() {
                    OrderState::Filled => CommandResult::empty(seq, Outcome::AlreadyFilled),
                    OrderState::Cancelled => CommandResult::empty(seq, Outcome::AlreadyCancelled),
                    OrderState::Open | OrderState::PartiallyFilled => {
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
        }
    }
}
