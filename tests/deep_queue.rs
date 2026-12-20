use ferrumbook_core::{AmendPolicy, Command, OrderBook, Session, Side};

#[test]
fn every_interior_offset_around_the_scan_threshold() {
    for depth in [127u64, 128, 129, 135, 136, 137] {
        let mut book = OrderBook::new();
        // Descending IDs prevent an accidental search by numeric order.
        let mut expected: Vec<_> = (0..depth).rev().collect();
        for &id in &expected {
            book.submit(id, Side::Buy, 100, 1).unwrap();
        }
        for i in 0..depth as usize {
            let id = expected.remove(i);
            assert_eq!(book.cancel(id), Ok(1));
            book.submit(id, Side::Buy, 100, 1).unwrap();
            expected.push(id);
            assert!(book
                .queue(Side::Buy, 100)
                .map(|o| o.id)
                .eq(expected.iter().copied()));
        }
    }
}

// A split deque can have interior hits on either side of the physical wrap.
// Reuse vacated IDs as well as slots, and check the entire surviving order.
#[test]
fn cancellations_across_a_wrapped_level_preserve_fifo() {
    for side in [Side::Buy, Side::Sell] {
        let mut book = OrderBook::new();
        let mut expected: Vec<_> = (0..1024).rev().collect();
        for &id in &expected {
            book.submit(id, side, 100, 1).unwrap();
        }
        for _ in 0..617 {
            let id = expected.remove(0);
            assert_eq!(book.cancel(id), Ok(1));
            book.submit(id, side, 100, 1).unwrap();
            expected.push(id);
        }
        for pos in [1023, 0, 1, 1019, 400, 640, 510] {
            let id = expected.remove(pos);
            assert_eq!(book.cancel(id), Ok(1));
            assert!(book.cancel(id).is_err());
            assert!(book
                .queue(side, 100)
                .map(|o| o.id)
                .eq(expected.iter().copied()));
        }
    }
}

#[test]
fn deep_requeue_then_restore_and_sweep_every_maker() {
    let mut session = Session::with_policy(AmendPolicy::ChangeRequeues);
    let mut expected: Vec<_> = (1..=10_000).collect();
    let mut seq = 0;
    for &order_id in &expected {
        seq += 1;
        session
            .process(
                seq,
                0,
                seq,
                Command::New {
                    order_id,
                    side: Side::Sell,
                    price: 10,
                    quantity: 1,
                },
            )
            .unwrap();
    }
    for pos in (0..8192).map(|_| 0).chain([9999, 9998, 1, 5000, 8999]) {
        let order_id = expected.remove(pos);
        let remaining = session.status(order_id).unwrap().remaining() + 1;
        seq += 1;
        let r = session
            .process(
                seq,
                0,
                seq,
                Command::AmendRemaining {
                    order_id,
                    remaining,
                },
            )
            .unwrap();
        assert_eq!(r.new_amendment().unwrap().priority.seq, seq);
        expected.push(order_id);
    }
    let mut resumed = Session::from_snapshot(&session.snapshot(), 0, session.policy()).unwrap();
    assert!(resumed
        .book()
        .queue(Side::Sell, 10)
        .map(|o| o.id)
        .eq(expected.iter().copied()));
    seq += 1;
    let fills = resumed
        .process(
            seq,
            0,
            seq,
            Command::New {
                order_id: 0,
                side: Side::Buy,
                price: 10,
                quantity: 18_197,
            },
        )
        .unwrap();
    assert!(fills.new_trades().iter().map(|t| t.maker).eq(expected));
    assert!(resumed.book().active_ids().is_empty());
}
