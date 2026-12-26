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

## Limit immediate-or-cancel

Use `Command::Ioc { order_id, side, price, quantity }` to consume only
eligible liquidity in price/FIFO order. The unfilled part is cancelled in
the same command. Every accepted IOC has zero remaining and no priority.
It ends `Filled` if fully executed, otherwise `Cancelled`, including a
zero-fill order. A later cancel or positive amendment returns `AlreadyFilled`
or `AlreadyCancelled`. Zero or negative amendments still fail validation first.

The session reserves the accepted order ID even when nothing trades. Invalid
orders reserve only the command ID. Changing `Ioc` to `New` on a retry is a
command conflict. An identical retry returns the first result with zero
new effects. The low-level `OrderBook::submit_ioc` tracks only active IDs.

## Which view should I read?

- **History** · `result(command_id)` returns the first decision, including
  rejections. Its trade list is in execution order. Identify a trade within
  the session by its original sequence and zero-based index in that list.
- **Downstream accounting** · Consume `new_trades()`, `newly_cancelled()` and
  `new_amendment()` once per delivery. Retries and rejections have no effects.
- **Live state** · `status(order_id)` includes terminal orders. It tracks
  the original quantity, fills, cancellations and quantity changes. The
  read-only `book()` shows active queues.

## Amend remaining lots

Select a policy once, when creating a session. The version 1 rules use
`ReduceKeeps` by default. It retains priority on reductions.
`ChangeRequeues` moves a reduced order to the tail. Both requeue increases.
No amendment changes side, limit or order ID.

```rust
use ferrumbook_core::{AmendPolicy, Command, Session, Side};

let mut s = Session::with_policy(AmendPolicy::ChangeRequeues);
let sell = Command::New { order_id: 40, side: Side::Sell, price: 100, quantity: 10 };
s.process(1, 0, 11, sell).unwrap();
let request = Command::AmendRemaining { order_id: 40, remaining: 4 };
let receipt = s.process(2, 0, 12, request).unwrap();
let change = receipt.new_amendment().unwrap();
assert_eq!(change.delta(), -6);
assert_eq!((change.previous_priority.seq, change.priority.seq), (1, 2));
let retry = s.process(3, 0, 12, request).unwrap();
assert_eq!(retry.result, receipt.result);
assert!(retry.new_amendment().is_none());
assert_eq!(s.amendments(40).len(), 1);
```

The target is the **unfilled** quantity. A reduction is recorded separately
from a cancellation. Original lots plus increases equal filled lots plus
reductions, cancelled lots and remaining lots. The cumulative fields
`filled`, `increased` and `reduced` use i128 to allow repeated top-ups.
Each individual trade and remaining quantity still uses i64.

`status(id).priority` retains the last queue acquisition, even after closure.
It is absent if the order never rested. A requeue updates that stamp even
when the order is alone. `amendments(id)` scans history on demand and sorts
accepted decisions by sequence. Setting the current remainder again is an
accepted no-op with a historical decision and no new effect.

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
5. An amendment with a nonpositive target returns `InvalidRemaining`.
   Use `Cancel` to remove the order. Positive targets follow the same
   existence and terminal-state checks as cancellations.

A session retains all first results, trades and accepted orders. Memory grows
with the history. A new session starts empty. Use a checkpoint to recover
earlier decisions. The caller is responsible for retaining the checkpoint
and any later inputs.

## Checkpoint a session

```rust
use ferrumbook_core::{AmendPolicy, Command, Session, Side};

let policy = AmendPolicy::ChangeRequeues;
let mut s = Session::identified(7, policy);
let sell = Command::New { order_id: 40, side: Side::Sell, price: 100, quantity: 10 };
let first = s.process(1, 100, 11, sell).unwrap();
let bytes = s.snapshot();
let mut next = Session::from_snapshot(&bytes, 7, policy).unwrap();
let retry = next.process(2, 101, 11, sell).unwrap();
assert!(retry.replayed);
assert_eq!(first.result, retry.result);
assert_eq!(next.book().active_ids(), [40]);
```

`restore(&bytes)` validates the snapshot against the receiving session ID
and policy before replacing its contents. Restoring an earlier checkpoint
rolls back the watermark. The default constructors use session ID zero.
Assign distinct IDs with `Session::identified` to separate instruments or runs.
