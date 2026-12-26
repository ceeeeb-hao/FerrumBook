use ferrumbook_core::{
    AmendPolicy::ReduceKeeps,
    BookError, Command, OrderBook, OrderState, Outcome, Session,
    Side::{Buy, Sell},
    SnapshotError,
};

const IOC: Command = Command::Ioc {
    order_id: 20,
    side: Buy,
    price: 100,
    quantity: 10,
};
fn maker(order_id: u64, quantity: i64) -> Command {
    Command::New {
        order_id,
        side: Sell,
        price: 100,
        quantity,
    }
}

#[test]
fn partial_ioc_retry_before_and_after_recovery() {
    let mut s = Session::new();
    s.process(1, 0, 11, maker(40, 4)).unwrap();
    let before = s.snapshot();
    assert_eq!(before, s.snapshot_v1().unwrap());
    let r = s.process(2, 0, 12, IOC).unwrap();
    assert_eq!(r.result.outcome, Outcome::Accepted);
    assert_eq!(r.new_trades().len(), 1);
    assert_eq!(
        (
            r.new_trades()[0].quantity,
            r.newly_cancelled(),
            r.result.remaining
        ),
        (4, 6, 0)
    );
    assert_eq!(s.status(40).unwrap().state(), OrderState::Filled);
    let status = s.status(20).unwrap();
    assert_eq!(status.state(), OrderState::Cancelled);
    assert_eq!(
        (
            status.filled,
            status.cancelled,
            status.remaining(),
            status.priority
        ),
        (4, 6, 0, None)
    );
    assert!(s.book().active_ids().is_empty());
    assert_eq!(s.snapshot_v1(), Err(SnapshotError::UnsupportedVersion));
    let after = s.snapshot();
    assert_eq!(after, include_bytes!("fixtures/ioc-v2.fb").as_slice());
    let mut upgraded = Session::from_snapshot(&before, 0, ReduceKeeps).unwrap();
    upgraded.process(2, 0, 12, IOC).unwrap();
    assert_eq!(upgraded.snapshot(), after);
    for mut session in [s, Session::from_snapshot(&after, 0, ReduceKeeps).unwrap()] {
        // A mistaken second execution would consume the new maker.
        session.process(3, 1, 13, maker(50, 9)).unwrap();
        let retry = session.process(4, 1, 12, IOC).unwrap();
        assert!(retry.replayed);
        assert_eq!(retry.result, r.result);
        assert_eq!((retry.new_trades().len(), retry.newly_cancelled()), (0, 0));
        let gtc = Command::New {
            order_id: 20,
            side: Buy,
            price: 100,
            quantity: 10,
        };
        for (id, cmd, expected) in [
            (12, gtc, Outcome::CommandConflict),
            (14, gtc, Outcome::DuplicateOrder),
            (15, IOC, Outcome::DuplicateOrder),
            (
                16,
                Command::Cancel { order_id: 20 },
                Outcome::AlreadyCancelled,
            ),
            (
                17,
                Command::AmendRemaining {
                    order_id: 20,
                    remaining: 1,
                },
                Outcome::AlreadyCancelled,
            ),
        ] {
            let receipt = session
                .process(session.watermark() + 1, 1, id, cmd)
                .unwrap();
            assert_eq!(receipt.result.outcome, expected);
        }
        assert_eq!(session.status(50).unwrap().remaining(), 9);
        assert_eq!(session.result(12).unwrap(), r.result.as_ref());
    }
}

#[test]
fn limit_fifo_sweep_and_sell_mirror() {
    for (side, opposite, best, outside) in [(Buy, Sell, 99, 101), (Sell, Buy, 101, 99)] {
        let mut book = OrderBook::new();
        for (id, price, qty) in [(90, 100, 2), (40, 100, 3), (30, best, 1), (10, outside, 7)] {
            book.submit(id, opposite, price, qty).unwrap();
        }
        assert_eq!(
            book.submit_ioc(90, side, 100, 12),
            Err(BookError::DuplicateActiveId)
        );
        assert_eq!(
            book.submit_ioc(1, side, 0, 12),
            Err(BookError::InvalidPrice)
        );
        assert_eq!(
            book.submit_ioc(1, side, 100, -1),
            Err(BookError::InvalidQuantity)
        );
        let r = book.submit_ioc(1, side, 100, 10).unwrap();
        assert_eq!(
            r.trades
                .iter()
                .map(|t| (t.maker, t.price, t.quantity))
                .collect::<Vec<_>>(),
            [(30, best, 1), (90, 100, 2), (40, 100, 3)]
        );
        assert_eq!(r.cancelled, 4);
        assert_eq!(book.active_ids(), [10]);
        assert_eq!(book.cancel(1), Err(BookError::NotActive));
        assert_eq!(book.submit_ioc(1, side, 100, 10).unwrap().cancelled, 10);
        assert_eq!(book.cancel(10), Ok(7));
    }
}

#[test]
fn full_fill_partial_maker_and_rejected_history() {
    let mut s = Session::new();
    let bad = Command::Ioc {
        order_id: 20,
        side: Buy,
        price: 100,
        quantity: 0,
    };
    assert_eq!(
        s.process(1, 0, 1, bad).unwrap().result.outcome,
        Outcome::InvalidOrder
    );
    assert!(s.status(20).is_none());
    assert!(s.snapshot_v1().is_err());
    let mut s = Session::from_snapshot(&s.snapshot(), 0, ReduceKeeps).unwrap();
    assert!(s.process(2, 0, 1, bad).unwrap().replayed);
    s.process(3, 0, 3, maker(40, 12)).unwrap();
    let fill = s.process(4, 0, 4, IOC).unwrap();
    assert_eq!((fill.result.remaining, fill.newly_cancelled()), (0, 0));
    assert_eq!(s.status(20).unwrap().state(), OrderState::Filled);
    assert_eq!(s.book().queue(Sell, 100).next().unwrap().remaining, 2);
    assert_eq!(
        s.process(5, 0, 5, Command::Cancel { order_id: 20 })
            .unwrap()
            .result
            .outcome,
        Outcome::AlreadyFilled
    );
}

#[test]
fn reject_resealed_ioc_edits_without_replacing_live_state() {
    let mut live = Session::new();
    live.process(1, 0, 1, maker(40, 12)).unwrap();
    let before = live.snapshot();
    let fixture = include_str!("fixtures/ioc-v2.fb");
    // Independently recomputed CRCs force validation past the checksum layer.
    for (from, to, crc, error) in [
        ("FB 2 2", "FB 1 1", "beb6f131", SnapshotError::InvalidFormat),
        (
            "R 2 accepted 0 6 1",
            "R 2 accepted 0 5 1",
            "1a208d1c",
            SnapshotError::InconsistentState,
        ),
    ] {
        let altered = fixture.replace(from, to).replace("c7b4b132", crc);
        assert_eq!(live.restore(altered.as_bytes()), Err(error));
        assert_eq!(live.snapshot(), before);
    }
}
