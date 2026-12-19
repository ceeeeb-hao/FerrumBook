# One command, two deliveries, one fill

A session owns one in-memory order book. Give each delivery a consecutive
sequence, a logical time in microseconds, a command ID and a command.
To retry, repeat the command ID and every business field at a new sequence.

```rust
use ferrumbook_core::{Command, OrderState, Session, Side};

let mut s = Session::new();
let sell = Command::New { order_id: 40, side: Side::Sell, price: 100, quantity: 10 };
let buy = Command::New { order_id: 20, side: Side::Buy, price: 100, quantity: 4 };

s.process(1, 100, 11, sell).unwrap();
let first = s.process(2, 100, 12, buy).unwrap();
assert_eq!(first.new_trades()[0].quantity, 4);

let cancel = s.process(3, 101, 13, Command::Cancel { order_id: 40 }).unwrap();
assert_eq!(cancel.newly_cancelled(), 6);

// Another delivery of command 12, after order 40 has left the book.
let retry = s.process(4, 105, 12, buy).unwrap();
assert!(retry.replayed);
assert_eq!((retry.seq, retry.result.seq), (4, 2));
assert_eq!(retry.result, first.result);
assert!(retry.new_trades().is_empty());
assert_eq!(s.status(40).unwrap().state(), OrderState::Cancelled);
assert_eq!(s.status(40).unwrap().filled, 4);
```

Run this example with `cargo test --doc --locked`.

## Which view should I read?

- **History** · `result(command_id)` returns the first decision, including
  rejections. Its trade list is in execution order. Identify a trade within
  the session by its original sequence and zero-based index in that list.
- **Downstream accounting** · Consume `new_trades()` and `newly_cancelled()`
  once per delivery. They return no effects on retries or rejections.
- **Live state** · `status(order_id)` includes terminal orders. It tracks
  the original quantity, cumulative fills and cancelled lots. The remaining
  quantity is the difference. The read-only `book()` shows active queues.

## Validation order

1. Sequences start at 1 with no gaps or repeats. Time can stay equal or
   advance. Invalid input returns `InputError` without moving either
   watermark or reserving IDs. All subsequent decisions consume the input.
2. Same command ID and same payload returns the saved result. A different
   payload yields `CommandConflict` at the new sequence and preserves the
   earlier decision. This check happens before inspecting the live order.
3. A new command with a nonpositive price or quantity is rejected as
   `InvalidOrder`. Only an accepted order reserves its order ID. It stays
   reserved after a full fill or cancellation. Reuse yields `DuplicateOrder`.
4. A fresh cancellation removes the full remainder or reports `UnknownOrder`,
   `AlreadyFilled` or `AlreadyCancelled`. A partially filled order that is
   later cancelled retains both quantities.

A session retains all first results, trades and accepted orders. Memory grows
with the history. Dropping it loses this history. A new session has a fresh
ID namespace. There is no durable retry guarantee across process restarts.
