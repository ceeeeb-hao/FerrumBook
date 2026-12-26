![FerrumBook · Twelve lots at one price. Order 40 leads in A and 30 leads in B.](docs/ferrumbook.svg)

**English** · [简体中文](README.zh-CN.md)　 | 　v0.0.1 preview · [MIT](LICENSE) · [Compatibility](docs/compatibility.md) · [Evidence](docs/evidence.md) · [Benchmarks](bench/results/README.md)

## Same depth. Different maker. What changed?

**FerrumBook is an embeddable Rust limit order book.** Replay the same orders under two rules, see when a seller loses its place and check who gets the next fill after a retry or restart.

At price 100, **#40** posts 10 lots, then **#30** posts 8. A buyer takes 4 from #40. The seller cuts the remaining 6 to 4. Does #40 still go first?

| [Six inputs](docs/priority.csv) | A · ReduceKeeps | B · ChangeRequeues |
| --- | --- | --- |
| 1–3 · Partial fill | #40 → #30 | #40 → #30 |
| 4 · Reduce | **#40** → #30 | **#30** → #40 |
| 5 · Retry | Original receipt 4 | Original receipt 4 |
| 6 · Buy one | **#40** fills, 11 lots left | **#30** fills, 11 lots left |

## Open the interactive review

Use Git, Rust 1.85+ and a native linker. After cloning, the core and CLI run offline with only the Rust standard library.

```sh
git clone --branch v0.0.1 --depth 1 https://github.com/ceeeeb-hao/FerrumBook.git
cd FerrumBook
cargo run --quiet --locked --offline -- --format html --out review.html
```

Open **review.html** in a browser. Select **#30** in either queue. It moves without sending a command. Advance to **6** for the first different recorded fill.

![After input 4 both queues have 12 lots. Order 30 leads only under policy B.](docs/review.png)

The synthetic buy at the bottom tests a copy of the book after **4**. It never enters the recorded history. The file contains all inputs, even when filtered.

[Review your own CSV](docs/review.md) · [Hand-worked rules](docs/priority.md) · [Try a deeper queue](docs/deep.csv)

## Can the right fill hide a bad restart?

Restart B after input 4. Sorting by creation time would silently put **#40** back in front. Losing the retry record would still give the fill to **#30**, but the receipt would point to input 5. [Check both failures](docs/snapshots.md).

The [walkthrough](examples/priority.rs) prints both policies. The [recovery example](examples/recovery.rs) saves B, exits and submits only the last two inputs on resume. Use fresh output paths for every run.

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

<details>
<summary>Full Rust example · amend, restore, retry and match</summary>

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

</details>

## Code guide

| Question | Start here |
| --- | --- |
| How do orders match? | [OrderBook](src/lib.rs) handles limit orders and full cancels for one instrument in price-time order |
| What survives a retry? | [Session](docs/session.md) retains first receipts and terminal orders. [Snapshots](src/session/snapshot.rs) preserve queue priority |
| Can a late fill cause an oversized replacement? | [Replay a 10-lot IOC](docs/order-events.md) with nine synthetic delivery scenarios |
| How do rules differ? | The [CLI](src/bin/ferrumbook/main.rs) compares up to 512 inputs in text, JSON or offline HTML |
| What checks the engine? | An [independent list model](tests/verification/model.rs) and an optional [MarketReplay adapter](adapters/marketreplay/README.md) |

Prices and quantities are integer ticks and lots. The policies are illustrative. Aggregate depth cannot recover venue priority. Session history grows in memory. [Scope and limits](docs/compatibility.md).

## How do we know?

- **Same rule, independent implementation.** A [list-based model](docs/verification.md) checks 13,550 bounded histories per policy plus seeded runs. Run `cargo test --locked --offline`.
- **Another engine.** The optional Linux [MarketReplay comparison](adapters/marketreplay/README.md) shrinks an injected FIFO failure from 1,004 commands to three. This comparison excludes amendments and checkpoints.
- **Performance trade-off.** On one Xeon D-1548 at 10,000 orders per price, median random cancel and amendment latency fell **7.2%** and **9.5%** respectively. At depth 100, middle cancels got **4.6% slower**. [Measured results](bench/results/README.md) · [Reproduce](bench/README.md).

[Reproduce the checks](docs/evidence.md) · [Planned reader trial](docs/trial.md) · [MIT license](LICENSE) © 2026 ceeeeb-hao
