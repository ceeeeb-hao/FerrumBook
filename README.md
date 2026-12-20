# FerrumBook

**Which order gets the next fill?** · [简体中文](README.zh-CN.md) · [Compatibility](docs/compatibility.md) · [Evidence](docs/evidence.md)

FerrumBook is an embeddable Rust limit order book. Follow a resting order through an amendment, a retry and a restart. See exactly when it loses its place.

## Same depth, different maker

At price 100, **#40** posts 10 lots, then **#30** posts 8. A buyer takes 4 from #40. The seller cuts its remaining 6 to 4, retries that command, and another buyer takes 1.

| [Six inputs](docs/priority.csv) | A · ReduceKeeps | B · ChangeRequeues |
| --- | --- | --- |
| 1–3 · After the partial fill | #40 → #30 | #40 → #30 |
| 4 · Reduce | **#40** → #30 | **#30** → #40 |
| 5 · Retry | Original receipt 4 | Original receipt 4 |
| 6 · Buy one | **#40** fills | **#30** fills |
| Final depth | 11 lots | 11 lots |

Restart B after input 4. Sorting by creation time would silently put **#40** back in front. Losing the retry record would still give the fill to **#30**, but the receipt would point to input 5. [Check both failures](docs/snapshots.md).

```sh
cargo run --quiet --locked --offline -- --format html --out review.html
```

From a fresh checkout, use Rust 1.85+ and a native linker. Open **review.html** locally. The core and CLI use only the standard library. One instrument, integer ticks and lots, limit orders, full cancels and size amendments. [Scope and limits](docs/compatibility.md).

![After input 4 both queues have 12 lots. Order 30 leads only under policy B.](docs/review.png)

Select **#30** in either queue. It moves without sending a command. Advance to **6** for the first different recorded fill. The synthetic buy below the queues tests a copy of the book after **4**. It never enters the recorded history.

[Try your own CSV](docs/review.md) · [Hand-worked rules](docs/priority.md) · [Try a deeper queue](docs/deep.csv)

## Restart in another process

Use fresh output paths for every run. The [walkthrough](examples/priority.rs) prints both policies. The [recovery example](examples/recovery.rs) saves B, exits and submits only the last two inputs on resume.

```sh
cargo run --quiet --locked --offline --example priority
cargo run --quiet --locked --offline --example recovery -- save target/after-four.fb
cargo run --quiet --locked --offline --example recovery -- resume target/after-four.fb
```

```text
saved    #4  30(8)@2 -> 40(4)@4
restored #4  30(8)@2 -> 40(4)@4
retry    #5  original=4 replayed=true new_amendment=false
fill     #6  maker=30 price=100 lots=1
```

`30(8)@2` means order 30 has eight lots left and acquired its position at input 2. Saving a checkpoint is the caller's responsibility. There is no automatic crash recovery.

## Embed the engine

Use a sibling Cargo application. Add the dependency to `Cargo.toml` and paste this shorter case into `src/main.rs`. Run `cargo run --offline`. Change the policy to `ReduceKeeps` and the final assertion will show **40** instead.

```toml
[dependencies]
ferrumbook-core = { path = "../FerrumBook" }
```

```rust
use ferrumbook_core::{AmendPolicy, Command, Session, Side};

fn main() {
    let policy = AmendPolicy::ChangeRequeues;
    let mut s = Session::identified(7, policy);
    let sell = |order_id| Command::New {
        order_id, side: Side::Sell, price: 100, quantity: 8,
    };
    s.process(1, 0, 11, sell(40)).unwrap();
    s.process(2, 0, 12, sell(30)).unwrap();
    let reduce = Command::AmendRemaining { order_id: 40, remaining: 4 };
    s.process(3, 0, 13, reduce).unwrap();

    let mut next = Session::from_snapshot(&s.snapshot(), 7, policy).unwrap();
    let retry = next.process(4, 0, 13, reduce).unwrap();
    assert!(retry.replayed && retry.new_amendment().is_none());
    let buy = Command::New { order_id: 50, side: Side::Buy, price: 100, quantity: 1 };
    let fill = next.process(5, 0, 14, buy).unwrap();
    assert_eq!(fill.new_trades()[0].maker, 30);
}
```

Use [Session](docs/session.md) for retries and terminal order history. Consume only fresh effects for accounting. The lower-level `OrderBook` tracks active IDs only.

## How do we know?

- **Same rule, independent implementation.** A [list-based model](docs/verification.md) checks 13,550 bounded histories per policy plus seeded runs. Run `cargo test --locked --offline`.
- **Another engine.** The optional Linux [MarketReplay comparison](adapters/marketreplay/README.md) shrinks an injected FIFO failure from 1,004 commands to three. This comparison excludes amendments and checkpoints.
- **Performance trade-off.** On one Xeon D-1548 at 10,000 orders per price, median random cancel and amendment latency fell **7.2%** and **9.5%** respectively. At depth 100, middle cancels got **4.6% slower**. [Measured results](bench/results/README.md) · [Reproduce](bench/README.md).

[Evidence and test commands](docs/evidence.md) · [Independent review guide](docs/trial.md)
