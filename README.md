# FerrumBook

**Who gets the next fill?** FerrumBook is an embeddable Rust limit order
book. It matches one instrument in price-time order and lets you inspect
the FIFO queue at any price.

## See the queue

Two sellers post at 100. Order 40 arrives before order 30. A buyer takes
four lots. Which seller is next?

```sh
cargo run --quiet --example priority
```

```text
asks   100  40(10)
asks   100  40(10)  30(8)
fill   maker=40 taker=20 price=100 lots=4
asks   100  40(6)  30(8)
```

**Order 40 still leads.** Its six remaining lots keep their place. A
depth feed would show only 14 lots at 100, hiding who gets the next fill.

[Read the example](examples/priority.rs) · [Follow the six-input scenario](docs/priority.md) · [Inspect the tests](tests/matching.rs)

## Use the book

```rust
use ferrumbook_core::{OrderBook, Side::{Buy, Sell}};

let mut book = OrderBook::new();
book.submit(40, Sell, 100, 10).unwrap();
book.submit(30, Sell, 100, 8).unwrap();
let buy = book.submit(20, Buy, 100, 4).unwrap();

assert_eq!(buy.trades[0].maker, 40);
assert_eq!(book.cancel(40), Ok(6));
assert_eq!(book.queue(Sell, 100).next().unwrap().id, 30);
```

- Prices and quantities are positive integer ticks and lots. Trades use
  the resting order's price. Unfilled quantity rests at the incoming limit.
- Cancelling removes all remaining lots and preserves the order of peers.
  The book scans only the affected price level to locate the order.
- The low-level `OrderBook` rejects duplicate **active** IDs. Use a
  `Session` when submitting commands that may be retried.

## What happens if a fill is delivered twice?

A buyer takes four lots from order 40. The seller cancels the remaining
six. Now the buyer's original command arrives again.

| Observation on retry | Result |
| --- | --- |
| Original trade | 4 lots at 100 |
| New volume to account for | 0 lots |
| Current state of order 40 | Cancelled, 4 filled and 6 cancelled |

The session returns the historical receipt without reopening either order.
[Run the retry example and see the rules](docs/session.md).

## Development

This early library uses the Rust standard library only. From a checkout,
run `cargo test --locked` with a Rust toolchain and a working native linker.
The priority example covers inputs 1–3 of the specification. Amendment
policies and snapshot recovery are planned.
