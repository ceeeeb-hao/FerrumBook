# FerrumBook

**Who gets the next fill?** FerrumBook is an embeddable Rust limit order
book. It matches one instrument in price-time order and lets you inspect
the FIFO queue at any price.

## Same depth, different maker

Two sellers post at 100. Order 40 arrives first, fills four lots and then
reduces its remaining quantity from six to four. Does it keep its place?

![The queue splits at input 4. A keeps order 40 first and B moves 30 ahead.](docs/review.png)

## Try the offline review

From a checkout with Rust 1.85 or later, run the following command and
open `review.html` in a browser. The report is a single file, works offline
and includes English and Chinese views.

```sh
cargo run --locked --offline -- --format html --out review.html
```

Click order **30** to see how another seller's amendment moves it forward.
Select input **6** to compare the recorded fills. The separate synthetic
buy tests what would have happened immediately after input **4**.
Use a new filename for each export.

[Review your own CSV](docs/review.md) · [Compare a deeper queue](docs/deep.csv) · [Session API](docs/session.md)

## Terminal walkthrough

```sh
cargo run --quiet --example priority
```

```text
seq  A  ReduceKeeps              | B  ChangeRequeues
  1  40(10)@1          post      | 40(10)@1          post
  2  40(10)@1 30(8)@2  post      | 40(10)@1 30(8)@2  post
  3  40(6)@1 30(8)@2   maker 40  | 40(6)@1 30(8)@2   maker 40
  4  40(4)@1 30(8)@2   keep      | 30(8)@2 40(4)@4   requeue
  5  40(4)@1 30(8)@2   retry     | 30(8)@2 40(4)@4   retry
  6  40(3)@1 30(8)@2   maker 40  | 30(7)@2 40(4)@4   maker 30
```

Read `40(4)@1` as order 40 with four lots left and priority from input 1.
**The queue splits at input 4.** Policy A keeps the seller in front.
Policy B moves it behind order 30. Retrying the amendment changes nothing.
The next one-lot buy fills against different makers even though both
books finish with eleven lots at 100.

[Example](examples/priority.rs) · [Six inputs](docs/priority.csv) · [Rules and hand-calculated results](docs/priority.md) · [Tests](tests/amendments.rs)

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
  Within a level the book checks both endpoints first. Interior lookups
  still take linear time in the worst case.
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

## How is the matching logic checked?

Hold the policy fixed and replay the same inputs through a second
implementation that scans a single list of orders. Each policy is checked
against 13,550 bounded short histories, six seeded histories and hand-worked
cases. The comparison reports the first mismatch with a replayable CSV prefix.

```sh
cargo test --offline --locked --test verification
```

[See the coverage and three deliberate faults](docs/verification.md).

### Can an independent engine see the same bug?

An optional Linux adapter runs FerrumBook against the C++ reference in
[MarketReplay](https://github.com/ceeeeb-hao/MarketReplay). Deliberately
move a partially filled order to the back in a temporary build. Price
levels still agree. The queue diverges at input **3** and the next
trade goes to order **30** instead of **40** at input **4**.

[Reproduce the fault and shrink 1,004 commands to three](adapters/marketreplay/README.md).
This comparison covers limit orders, cancels, rejections and retries.
Amendments stay in the Rust model checks.

## Who gets the fill after a restart?

Under `ChangeRequeues`, order 40 gave up its place when it reduced its
quantity at input 4. Save that state, exit and resume in another process
with a fresh file path.

```sh
cargo run --quiet --offline --locked --example recovery -- save target/cut4-example.fb
cargo run --quiet --offline --locked --example recovery -- resume target/cut4-example.fb
```

```text
saved    #4  30(8)@2 -> 40(4)@4
restored #4  30(8)@2 -> 40(4)@4
retry    #5  original=4 replayed=true new_amendment=false
fill     #6  maker=30 price=100 lots=1
```

Sorting by creation time would give the fill to 40. Losing the retry
record would change the receipt even if the fill still went to 30.
[Run both recovery checks](docs/snapshots.md).

## How much does queue position matter?

On one Xeon D-1548, at 10,000 orders per price, checking the endpoints
first and scanning long queues in blocks cut median random cancellation
latency by **7.2%** and amendment latency by **9.5%** across six pairs.
At depth 100, cancelling the middle order got **4.6% slower**.
These are single-writer Rust session calls on synthetic inputs.

[See latency distributions and trade-offs](bench/results/README.md) · [Reproduce the experiment](bench/README.md)

## Development

The library and CLI use the Rust standard library only. From a checkout,
run `cargo test --locked` with a Rust toolchain and a working native linker.
Session history lives in memory. Callers choose when to save and reload a
checkpoint. There is no automatic persistence or crash-safe write protocol.
