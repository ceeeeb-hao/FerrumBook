use ferrumbook_core::{BookError, OrderBook, Side, Side::*, Trade};

fn queue(book: &OrderBook, side: Side, price: i64) -> Vec<(u64, i64)> {
    book.queue(side, price)
        .map(|o| (o.id, o.remaining))
        .collect()
}

fn fill(maker: u64, taker: u64, price: i64, quantity: i64) -> Trade {
    Trade {
        maker,
        taker,
        price,
        quantity,
    }
}

#[test]
fn frozen_prefix_preserves_the_first_sellers_priority() {
    // Only the first three fixture rows are basic limit orders. Do not
    // silently treat the future amend or its retry as a cancel and replace.
    let rows: Vec<_> = include_str!("../docs/priority.csv")
        .lines()
        .skip(1)
        .collect();
    assert_eq!(rows.len(), 6);
    let expected = [
        vec![(40, 10)],
        vec![(40, 10), (30, 8)],
        vec![(40, 6), (30, 8)],
    ];
    let mut book = OrderBook::new();
    for (i, row) in rows[..3].iter().enumerate() {
        let fields: Vec<_> = row.split(',').collect();
        let [seq, cmd, "new", id, side, price, qty, ""] = fields[..] else {
            panic!("unexpected limit fixture row {row}");
        };
        assert_eq!(seq, (i + 1).to_string());
        assert_eq!(seq, cmd);
        let side = match side {
            "buy" => Buy,
            "sell" => Sell,
            _ => panic!("invalid side"),
        };
        let result = book
            .submit(
                id.parse().unwrap(),
                side,
                price.parse().unwrap(),
                qty.parse().unwrap(),
            )
            .unwrap();
        if i == 2 {
            assert_eq!(result.trades, [fill(40, 20, 100, 4)]);
            assert_eq!(result.remaining, 0);
        } else {
            assert!(result.trades.is_empty());
            assert_eq!(result.remaining, expected[i].last().unwrap().1);
        }
        assert_eq!(queue(&book, Sell, 100), expected[i]);
        assert_eq!(book.best_price(Buy), None);
    }
    assert_eq!(book.cancel(40), Ok(6));
    assert_eq!(queue(&book, Sell, 100), [(30, 8)]);
}

#[test]
fn buy_sweeps_asks_in_price_then_fifo_order_and_rests_at_limit() {
    let mut book = OrderBook::new();
    for (id, price, lots) in [(10, 101, 3), (90, 98, 2), (20, 98, 5), (1, 105, 4)] {
        book.submit(id, Sell, price, lots).unwrap();
    }
    assert_eq!(book.best_price(Sell), Some(98));
    let buy = book.submit(7, Buy, 103, 12).unwrap();
    assert_eq!(
        buy.trades,
        [fill(90, 7, 98, 2), fill(20, 7, 98, 5), fill(10, 7, 101, 3)]
    );
    assert_eq!(buy.remaining, 2);
    assert_eq!(book.best_price(Buy), Some(103));
    assert_eq!(queue(&book, Buy, 103), [(7, 2)]);
    assert_eq!(book.best_price(Sell), Some(105));
    assert_eq!(queue(&book, Sell, 105), [(1, 4)]);
    assert_eq!(book.cancel(7), Ok(2));
    assert_eq!(book.best_price(Buy), None);
}

#[test]
fn sell_takes_highest_bids_first_then_stops_mid_queue() {
    let mut book = OrderBook::new();
    for (id, price) in [(4, 99), (3, 100), (2, 102), (1, 100)] {
        book.submit(id, Buy, price, 5).unwrap();
    }
    assert_eq!(book.best_price(Buy), Some(102));
    let sell = book.submit(0, Sell, 100, 7).unwrap();
    assert_eq!(sell.trades, [fill(2, 0, 102, 5), fill(3, 0, 100, 2)]);
    assert_eq!(queue(&book, Buy, 100), [(3, 3), (1, 5)]);
    let next = book.submit(7, Sell, 100, 10).unwrap();
    assert_eq!(next.trades, [fill(3, 7, 100, 3), fill(1, 7, 100, 5)]);
    assert_eq!(next.remaining, 2);
    assert_eq!(book.best_price(Buy), Some(99));
    assert_eq!(queue(&book, Sell, 100), [(7, 2)]);
}

#[test]
fn exact_fill_removes_both_orders_and_empty_level() {
    for (maker, taker) in [(Buy, Sell), (Sell, Buy)] {
        let mut book = OrderBook::new();
        book.submit(8, maker, 101, 4).unwrap();
        let execution = book.submit(3, taker, 101, 4).unwrap();
        assert_eq!(execution.remaining, 0);
        assert_eq!(execution.trades, [fill(8, 3, 101, 4)]);
        assert_eq!(book.cancel(8), Err(BookError::NotActive));
        assert_eq!(book.cancel(3), Err(BookError::NotActive));
        assert_eq!(book.best_price(Buy), None);
        assert_eq!(book.best_price(Sell), None);
        assert_eq!(book.queue(maker, 101).count(), 0);
        book.submit(4, maker, 101, 2).unwrap();
        assert_eq!(queue(&book, maker, 101), [(4, 2)]);
    }
}

#[test]
fn cancel_middle_preserves_every_survivors_position() {
    let mut book = OrderBook::new();
    for id in [6, 5, 4, 3, 2] {
        book.submit(id, Buy, 100, 1).unwrap();
    }
    assert_eq!(book.cancel(4), Ok(1));
    assert_eq!(book.cancel(4), Err(BookError::NotActive));
    assert_eq!(book.cancel(99), Err(BookError::NotActive));
    let sweep = book.submit(1, Sell, 100, 4).unwrap();
    assert_eq!(sweep.trades, [6, 5, 3, 2].map(|id| fill(id, 1, 100, 1)));
}

#[test]
fn reject_before_matching_or_reserving_an_id() {
    let mut book = OrderBook::new();
    book.submit(5, Sell, 1, 3).unwrap();
    book.submit(6, Sell, 2, 1).unwrap();
    assert_eq!(book.submit(6, Buy, 1, 3), Err(BookError::DuplicateActiveId));
    for invalid in [0, -1, i64::MIN] {
        assert_eq!(
            book.submit(7, Buy, invalid, 1),
            Err(BookError::InvalidPrice)
        );
        assert_eq!(
            book.submit(7, Buy, 1, invalid),
            Err(BookError::InvalidQuantity)
        );
    }
    assert_eq!(
        book.submit(7, Buy, 1, 3).unwrap().trades,
        [fill(5, 7, 1, 3)]
    );
    assert_eq!(book.cancel(6), Ok(1));
}

#[test]
fn individual_fills_do_not_require_a_narrow_level_total() {
    let mut book = OrderBook::new();
    let max = i64::MAX;
    book.submit(u64::MAX, Sell, max, max - 1).unwrap();
    book.submit(0, Sell, max, max).unwrap();
    let buy = book.submit(1, Buy, max, max).unwrap();
    assert_eq!(
        buy.trades,
        [fill(u64::MAX, 1, max, max - 1), fill(0, 1, max, 1)]
    );
    assert_eq!(book.cancel(0), Ok(max - 1));
}
