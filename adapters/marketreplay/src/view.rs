//! Project the actual session state. Never reconstruct a second book from input.
use crate::{input::Mode, Result};
use ferrumbook_core::{Command, OrderBook, Outcome, Receipt, Side, Trade};
use serde_json::{json, Value};

fn fills(trades: &[Trade]) -> Vec<Value> {
    trades
        .iter()
        .map(|t| {
            json!({
                "maker":t.maker.to_string(),"taker":t.taker.to_string(),
                "price":t.price.to_string(),"quantity":t.quantity.to_string()
            })
        })
        .collect()
}

fn rows(book: &OrderBook, side: Side, aggregate: bool) -> Result<Vec<Value>> {
    let mut prices = book.prices(side);
    let mut rows = Vec::new();
    // Only the order of price levels changes with side. FIFO never reverses.
    while let Some(price) = match side {
        Side::Buy => prices.next_back(),
        Side::Sell => prices.next(),
    } {
        let mut queue = book.queue(side, price);
        if aggregate {
            let quantity = queue
                .try_fold(0i64, |sum, o| sum.checked_add(o.remaining))
                .ok_or("aggregate level exceeds signed 64-bit lots")?;
            rows.push(json!({"price":price.to_string(),"quantity":quantity.to_string()}));
        } else {
            rows.extend(queue.map(|o| {
                json!({"order_id":o.id.to_string(),
                "price":price.to_string(),"quantity":o.remaining.to_string()})
            }));
        }
    }
    Ok(rows)
}

pub fn project(
    mode: Mode,
    book: &OrderBook,
    delivery: &crate::input::Delivery,
    r: &Receipt,
) -> Result<Value> {
    match mode {
        Mode::Trades => return Ok(json!({"trades":fills(r.new_trades())})),
        Mode::Aggregate => {
            return Ok(
                json!({"bids":rows(book,Side::Buy,true)?,"asks":rows(book,Side::Sell,true)?}),
            )
        }
        Mode::Full => {}
    }
    let order_id = match delivery.command {
        Command::New { order_id, .. } | Command::Cancel { order_id } => order_id,
        Command::AmendRemaining { .. } => return Err("amendments are outside protocol 1".into()),
        Command::Ioc { .. } => return Err("IOC is outside protocol 1".into()),
    };
    let original = &r.result;
    let outcome = match original.outcome {
        Outcome::Accepted => "accepted",
        Outcome::InvalidOrder => "invalid_order",
        Outcome::DuplicateOrder => "duplicate_order",
        Outcome::UnknownOrder => "unknown_order",
        Outcome::AlreadyFilled => "already_filled",
        Outcome::AlreadyCancelled => "already_cancelled",
        Outcome::CommandConflict => "command_conflict",
        Outcome::InvalidRemaining => return Err("unexpected amendment outcome".into()),
    };
    // Replay the historical receipt, but count only this delivery's fresh effects.
    let receipt = json!({
        "type":"receipt", "seq":r.seq.to_string(),"time_us":delivery.time.to_string(),
        "command_id":r.command_id.to_string(),"order_id":order_id.to_string(),
        "original_seq":original.seq.to_string(),"outcome":outcome,"replayed":r.replayed,
        "remaining":original.remaining.to_string(),"cancelled":original.cancelled.to_string(),
        "trades":fills(&original.trades),"new_trade_count":r.new_trades().len().to_string(),
        "newly_cancelled":r.newly_cancelled().to_string()
    });
    let ids: Vec<_> = book
        .active_ids()
        .into_iter()
        .map(|id| id.to_string())
        .collect();
    Ok(json!({"receipt":receipt,"active_ids":ids,
        "bids":rows(book,Side::Buy,false)?,"asks":rows(book,Side::Sell,false)?}))
}
