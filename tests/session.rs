use ferrumbook_core::{
    Command, InputError, OrderState, Outcome, Receipt, Session, Side, Side::*, Trade,
};

fn limit(order_id: u64, side: Side, price: i64, quantity: i64) -> Command {
    Command::New {
        order_id,
        side,
        price,
        quantity,
    }
}

fn cancel(order_id: u64) -> Command {
    Command::Cancel { order_id }
}

fn send(session: &mut Session, id: u64, command: Command) -> Receipt {
    session
        .process(session.watermark() + 1, 0, id, command)
        .unwrap()
}

fn assert_replay(original: &Receipt, retry: &Receipt) {
    assert!(!original.replayed);
    assert!(retry.replayed);
    assert!(retry.seq > original.seq);
    assert_eq!(retry.command_id, original.command_id);
    assert_eq!(retry.result, original.result);
    assert_eq!(retry.result.seq, original.seq);
    assert!(retry.new_trades().is_empty());
    assert_eq!(retry.newly_cancelled(), 0);
}

#[test]
fn partial_fill_then_cancel_preserves_history_without_duplicate_effects() {
    let mut s = Session::new();
    let sell = limit(40, Sell, 100, 10);
    let buy = limit(20, Buy, 100, 4);
    let posted = send(&mut s, 1, sell);
    assert_eq!(s.status(40).unwrap().state(), OrderState::Open);
    let bought = send(&mut s, 2, buy);
    assert_eq!(
        bought.new_trades(),
        &[Trade {
            maker: 40,
            taker: 20,
            price: 100,
            quantity: 4
        }]
    );
    assert_eq!(s.status(20).unwrap().state(), OrderState::Filled);
    assert_eq!(s.status(40).unwrap().state(), OrderState::PartiallyFilled);
    assert_eq!(s.status(40).unwrap().remaining(), 6);

    let removed = send(&mut s, 3, cancel(40));
    assert_eq!(removed.newly_cancelled(), 6);
    assert_replay(&removed, &send(&mut s, 3, cancel(40)));
    assert_replay(&bought, &send(&mut s, 2, buy));
    assert_replay(&posted, &send(&mut s, 1, sell));
    assert_eq!(s.result(1).unwrap().remaining, 10);
    let closed = s.status(40).unwrap();
    assert_eq!(closed.state(), OrderState::Cancelled);
    assert_eq!(
        (closed.filled, closed.cancelled, closed.remaining()),
        (4, 6, 0)
    );
    assert_eq!(s.book().best_price(Sell), None);
    assert_eq!(s.book().best_price(Buy), None);
    assert_eq!(
        send(&mut s, 4, cancel(40)).result.outcome,
        Outcome::AlreadyCancelled
    );
    assert_eq!(
        send(&mut s, 5, cancel(20)).result.outcome,
        Outcome::AlreadyFilled
    );
}

#[test]
fn invalid_orders_reserve_only_the_command_id() {
    let mut s = Session::new();
    for (id, command) in [(10, limit(7, Buy, 0, 1)), (11, limit(7, Buy, 1, -1))] {
        let rejected = send(&mut s, id, command);
        assert_eq!(rejected.result.outcome, Outcome::InvalidOrder);
        assert_eq!(s.status(7), None);
        assert_eq!(
            send(&mut s, id, limit(7, Buy, 1, 1)).result.outcome,
            Outcome::CommandConflict
        );
        assert_replay(&rejected, &send(&mut s, id, command));
    }
    assert_eq!(
        send(&mut s, 12, limit(7, Buy, 1, 1)).result.outcome,
        Outcome::Accepted
    );
    assert_eq!(
        send(&mut s, 10, limit(7, Buy, 0, 1)).result.outcome,
        Outcome::InvalidOrder
    );
}

#[test]
fn a_rejected_cancel_stays_rejected_after_the_order_arrives() {
    let mut s = Session::new();
    let rejected = send(&mut s, 0, cancel(5));
    assert_eq!(rejected.result.outcome, Outcome::UnknownOrder);
    send(&mut s, 1, limit(5, Sell, 100, 2));
    assert_replay(&rejected, &send(&mut s, 0, cancel(5)));
    assert_eq!(send(&mut s, 2, cancel(5)).newly_cancelled(), 2);
}

#[test]
fn closed_and_active_ids_cannot_trade_again_as_new_orders() {
    let mut s = Session::new();
    send(&mut s, 1, limit(11, Sell, 100, 1));
    send(&mut s, 2, limit(22, Buy, 100, 1));
    send(&mut s, 3, limit(33, Buy, 99, 3));
    send(&mut s, 4, cancel(33));
    send(&mut s, 5, limit(44, Sell, 100, 4));

    // Every duplicate crosses and would consume the entire level if validation ran late.
    for id in [11, 22, 33, 44] {
        let duplicate = send(&mut s, id, limit(id, Buy, 101, 4));
        assert_eq!(duplicate.result.outcome, Outcome::DuplicateOrder);
        assert!(duplicate.new_trades().is_empty());
        assert_eq!(s.status(44).unwrap().remaining(), 4);
    }
    assert_eq!(send(&mut s, 6, cancel(44)).newly_cancelled(), 4);
}

#[test]
fn conflicts_never_replace_the_first_decision_or_change_fifo() {
    let mut s = Session::new();
    let command = limit(5, Sell, 100, 2);
    let first = send(&mut s, 7, command);
    send(&mut s, 8, limit(4, Sell, 100, 3));
    for changed in [
        limit(6, Sell, 100, 2),
        limit(5, Buy, 100, 2),
        limit(5, Sell, 99, 2),
        limit(5, Sell, 100, 3),
        cancel(5),
    ] {
        let conflict = send(&mut s, 7, changed);
        assert!(!conflict.replayed);
        assert_eq!(conflict.result.seq, conflict.seq);
        assert_eq!(conflict.result.outcome, Outcome::CommandConflict);
        assert!(conflict.new_trades().is_empty());
        assert_eq!(conflict.newly_cancelled(), 0);
        assert_eq!(s.result(7), Some(first.result.as_ref()));
    }
    assert_replay(&first, &send(&mut s, 7, command));
    let ids: Vec<_> = s.book().queue(Sell, 100).map(|o| o.id).collect();
    assert_eq!(ids, [5, 4]);
    assert_eq!(s.watermark(), 8);
}

#[test]
fn input_errors_do_not_advance_time_sequence_or_command_history() {
    let mut s = Session::new();
    let cmd = limit(0, Sell, 10, 5);
    assert_eq!(s.process(0, 1, 1, cmd), Err(InputError::InvalidSequence));
    let first = s.process(1, 10, 1, cmd).unwrap();
    assert_eq!(s.process(1, 11, 1, cmd), Err(InputError::InvalidSequence));
    assert_eq!(
        s.process(3, 11, 2, cancel(0)),
        Err(InputError::InvalidSequence)
    );
    assert_eq!(
        s.process(2, 9, 2, cancel(0)),
        Err(InputError::TimeWentBackwards)
    );
    assert_eq!((s.watermark(), s.time_us()), (1, 10));
    assert!(s.result(2).is_none());

    let retry = s.process(2, 12, 1, cmd).unwrap();
    assert_replay(&first, &retry);
    assert_eq!(s.process(3, 11, 1, cmd), Err(InputError::TimeWentBackwards));
    let conflict = s.process(3, 15, 1, cancel(0)).unwrap();
    assert_eq!(conflict.result.outcome, Outcome::CommandConflict);
    assert_eq!((s.watermark(), s.time_us()), (3, 15));
    assert_eq!(s.process(4, 15, 2, cancel(0)).unwrap().newly_cancelled(), 5);
    assert_eq!(
        s.process(5, 16, 3, cancel(0)).unwrap().result.outcome,
        Outcome::AlreadyCancelled
    );
    assert_eq!((s.watermark(), s.time_us()), (5, 16));
}

#[test]
fn sweep_then_rest_updates_both_roles_and_preserves_trade_order_on_retry() {
    let mut s = Session::new();
    let max = i64::MAX;
    send(&mut s, 1, limit(10, Buy, 99, max - 3));
    send(&mut s, 2, limit(20, Buy, 100, 1));
    let sweep = limit(u64::MAX, Sell, 99, max);
    let posted = send(&mut s, u64::MAX, sweep);
    assert_eq!(
        posted
            .new_trades()
            .iter()
            .map(|t| t.maker)
            .collect::<Vec<_>>(),
        [20, 10]
    );
    assert_eq!(posted.result.remaining, 2);
    for id in [10, 20] {
        assert_eq!(s.status(id).unwrap().state(), OrderState::Filled);
    }
    send(&mut s, 3, limit(30, Buy, 99, 2));
    assert_replay(&posted, &send(&mut s, u64::MAX, sweep));
    let done = s.status(u64::MAX).unwrap();
    assert_eq!(done.filled, i128::from(max));
    assert_eq!(done.state(), OrderState::Filled);
    assert_eq!(s.book().best_price(Sell), None);
}
