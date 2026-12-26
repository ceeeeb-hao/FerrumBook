//! Deterministic limit matching for one instrument, in caller submission order.
//!
//! Prices are integer ticks and quantities are integer lots. A resting order
//! keeps its queue position on a partial fill. There is no wall clock.
//!
//! [`OrderBook`] tracks active IDs only. Use [`Session`] for sequenced
//! commands, same-price amendments, retry-safe receipts and order history.

#![forbid(unsafe_code)]

mod amend;
mod session;
pub use amend::{AmendDecision, AmendPolicy, Amendment, Priority};
pub use session::snapshot::{SnapshotError, SESSION_RULE_VERSION, SNAPSHOT_VERSION};
pub use session::{
    Command, CommandResult, InputError, OrderState, OrderStatus, Outcome, Receipt, Session,
};

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;

/// Direction of a limit order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

/// A visible order at a single price level, in FIFO order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestingOrder {
    pub id: u64,
    pub remaining: i64,
}

/// One execution at the resting order's price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trade {
    pub maker: u64,
    pub taker: u64,
    pub price: i64,
    pub quantity: i64,
}

/// Trades in execution order and the incoming quantity left on the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    pub trades: Vec<Trade>,
    pub remaining: i64,
}

/// Terminal result of a limit IOC. No part of the taker can rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IocExecution {
    pub trades: Vec<Trade>,
    pub cancelled: i64,
}

/// A rejected operation leaves both sides of the book unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookError {
    InvalidPrice,
    InvalidQuantity,
    DuplicateActiveId,
    NotActive,
}

impl fmt::Display for BookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPrice => "limit price must be positive",
            Self::InvalidQuantity => "quantity must be positive",
            Self::DuplicateActiveId => "order ID is already active",
            Self::NotActive => "order ID is not active",
        })
    }
}

impl std::error::Error for BookError {}

fn validate_limit(price: i64, quantity: i64) -> Result<(), BookError> {
    if price <= 0 {
        return Err(BookError::InvalidPrice);
    }
    if quantity <= 0 {
        return Err(BookError::InvalidQuantity);
    }
    Ok(())
}

type Levels = BTreeMap<i64, VecDeque<RestingOrder>>;

/// A single-writer book. Only nonempty levels and active IDs are retained.
#[derive(Debug, Default)]
pub struct OrderBook {
    bids: Levels,
    asks: Levels,
    // This index is for lookup only. Iteration over it must never decide priority.
    active: HashMap<u64, (Side, i64)>,
}

impl OrderBook {
    pub fn new() -> Self {
        Self::default()
    }

    /// Best resting bid (Buy) or ask (Sell).
    pub fn best_price(&self, side: Side) -> Option<i64> {
        match side {
            Side::Buy => self.bids.last_key_value(),
            Side::Sell => self.asks.first_key_value(),
        }
        .map(|(&price, _)| price)
    }

    /// Occupied prices in ascending order. Reverse this iterator for best bid first.
    pub fn prices(&self, side: Side) -> impl DoubleEndedIterator<Item = i64> + '_ {
        let levels = match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        };
        levels.keys().copied()
    }

    /// Snapshot the lookup index independently of queue traversal.
    pub fn active_ids(&self) -> Vec<u64> {
        let mut ids: Vec<_> = self.active.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Borrow a level from oldest to newest. A missing level yields no orders.
    pub fn queue(&self, side: Side, price: i64) -> impl Iterator<Item = &RestingOrder> {
        let levels = match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        };
        levels.get(&price).into_iter().flatten()
    }

    /// Match eligible makers first, then rest any remainder at the limit.
    ///
    /// # Errors
    /// Rejects a nonpositive price or quantity, or an already active ID.
    pub fn submit(
        &mut self,
        id: u64,
        side: Side,
        limit: i64,
        quantity: i64,
    ) -> Result<Execution, BookError> {
        let (trades, remaining) = self.cross(id, side, limit, quantity)?;
        if remaining > 0 {
            self.levels_mut(side)
                .entry(limit)
                .or_default()
                .push_back(RestingOrder { id, remaining });
            self.active.insert(id, (side, limit));
        }
        Ok(Execution { trades, remaining })
    }

    /// Match immediately at the limit or better, then cancel any unfilled lots.
    /// The taker never enters the queue or the active ID index.
    ///
    /// # Errors
    /// Same validation as [`Self::submit`], before any maker is changed.
    pub fn submit_ioc(
        &mut self,
        id: u64,
        side: Side,
        limit: i64,
        quantity: i64,
    ) -> Result<IocExecution, BookError> {
        let (trades, cancelled) = self.cross(id, side, limit, quantity)?;
        Ok(IocExecution { trades, cancelled })
    }

    // Only the caller decides what happens to the unmatched quantity.
    fn cross(
        &mut self,
        id: u64,
        side: Side,
        limit: i64,
        quantity: i64,
    ) -> Result<(Vec<Trade>, i64), BookError> {
        validate_limit(limit, quantity)?;
        // Check before crossing. Even a fully marketable duplicate must not trade.
        if self.active.contains_key(&id) {
            return Err(BookError::DuplicateActiveId);
        }

        let mut remaining = quantity;
        let mut trades = Vec::new();
        while remaining > 0 {
            let best = match side {
                Side::Buy => self.asks.first_entry().filter(|e| *e.key() <= limit),
                Side::Sell => self.bids.last_entry().filter(|e| *e.key() >= limit),
            };
            let Some(mut level) = best else { break };
            let price = *level.key();
            let queue = level.get_mut();

            // Drain this price before looking up another. A partially filled
            // maker stays at the front, even when its ID sorts after its peers.
            while remaining > 0 {
                let Some(maker) = queue.front_mut() else {
                    break;
                };
                let filled = remaining.min(maker.remaining);
                trades.push(Trade {
                    maker: maker.id,
                    taker: id,
                    price,
                    quantity: filled,
                });
                remaining -= filled;
                maker.remaining -= filled;
                if maker.remaining == 0 {
                    self.active.remove(&maker.id);
                    queue.pop_front();
                }
            }
            if queue.is_empty() {
                level.remove();
            }
        }

        Ok((trades, remaining))
    }

    /// Remove the entire remainder, preserving the relative order of peers.
    /// Locating either endpoint takes constant time. Interior orders still
    /// require a linear scan and may require shifting their neighbors.
    ///
    /// # Errors
    /// Returns [`BookError::NotActive`] if there is no such resting order.
    pub fn cancel(&mut self, id: u64) -> Result<i64, BookError> {
        let &(side, price) = self.active.get(&id).ok_or(BookError::NotActive)?;
        let levels = self.levels_mut(side);
        let queue = levels.get_mut(&price).expect("active ID has a price level");
        // A swap removal would silently change FIFO priority.
        let order = queue
            .remove(Self::position(queue, id))
            .expect("order found");
        if queue.is_empty() {
            levels.remove(&price);
        }
        self.active.remove(&id);
        Ok(order.remaining)
    }

    // Only a session can supply a validated decision. The price, side and
    // active index stay intact, so there is no new submission or crossing.
    fn amend(&mut self, change: &Amendment) {
        let id = change.order_id;
        let (side, price) = self.active[&id];
        let queue = self.levels_mut(side).get_mut(&price).expect("active level");
        let index = Self::position(queue, id);
        debug_assert_eq!(queue[index].remaining, change.previous_remaining);
        queue[index].remaining = change.remaining;
        if change.decision.requeues() && index + 1 < queue.len() {
            let order = queue.remove(index).expect("order found");
            queue.push_back(order);
        }
    }

    fn position(queue: &VecDeque<RestingOrder>, id: u64) -> usize {
        // Both callers already resolved an active ID at a nonempty level.
        // Repeated changes to the newest order need no walk through its peers.
        if queue[0].id == id {
            return 0;
        }
        let last = queue.len() - 1;
        if queue[last].id == id {
            return last;
        }

        // The block scan costs more than it saves on shallow levels. Keep
        // the simple search there (see bench/README.md for the comparison).
        if queue.len() < 128 {
            return queue.iter().position(|o| o.id == id).expect("active order");
        }

        // Search the physical slices without moving the head. Only the second
        // slice needs an offset to recover the logical FIFO position.
        let (first, second) = queue.as_slices();
        let find = |part: &[RestingOrder]| {
            const WIDTH: usize = 8;
            let mut blocks = part.chunks_exact(WIDTH);
            // Check a whole block before branching. Only a matching block
            // needs a second pass to recover the individual FIFO position.
            for (i, block) in blocks.by_ref().enumerate() {
                if block
                    .iter()
                    .fold(false, |hit, order| hit | (order.id == id))
                {
                    return block.iter().position(|o| o.id == id).map(|j| i * WIDTH + j);
                }
            }
            let tail = blocks.remainder();
            tail.iter()
                .position(|o| o.id == id)
                .map(|j| part.len() - tail.len() + j)
        };
        find(first)
            .or_else(|| find(second).map(|i| first.len() + i))
            .expect("active ID has a resting order")
    }

    fn levels_mut(&mut self, side: Side) -> &mut Levels {
        match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        }
    }
}
