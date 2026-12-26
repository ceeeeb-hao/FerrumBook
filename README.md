<div align="center">

![FerrumBook · FIFO](docs/ferrumbook.svg)

[![Rust 1.85+](https://img.shields.io/badge/Rust-1.85%2B-b64e23)](Cargo.toml)
[![Linux and Windows](https://img.shields.io/badge/Linux_%7C_Windows-284675)](docs/compatibility.md)
[![MIT](https://img.shields.io/badge/license-MIT-007a70)](LICENSE)

**An embeddable Rust limit order book. Follow a fill from queue priority to client decisions.**

[Quick start](#quick-start) · [Rust example](#embed-the-engine) · [IOC replay](docs/order-events.md) · [Evidence](docs/evidence.md) · [简体中文](README.zh-CN.md)

</div>

## Same price, same depth. Who gets the next fill?

Two sellers queue at 100. **#40** posts 10 lots, then **#30** posts 8.
After selling 4, #40 cuts its remaining quantity from 6 to 4. Both books
now show **12 lots**. Only one still puts #40 first.

[![Inputs 3–6. Reducing #40 changes the queue under B. Retrying changes nothing. The next lot goes to #40 under A and #30 under B.](docs/queue.gif)](https://github.com/ceeeeb-hao/FerrumBook/raw/refs/heads/main/docs/ferrumbook-demo.zip)

**[Download both interactive demos · ZIP, 22 KiB](https://github.com/ceeeeb-hao/FerrumBook/raw/refs/heads/main/docs/ferrumbook-demo.zip)** · [Still image](docs/review.png) · [Six inputs](docs/priority.csv)

Unzip and open **queue.html**. Select **#30** at input **4** to see how it moves
without sending a command. Switch back to **All orders** to see the retry
at **5** and the next buy at **6**. A keeps the original order and fills
**#40**. B sends #40 to the back and fills **#30**.
Both finish with **11 lots**. [Work through the rules](docs/priority.md).

## Four lots filled. Why would a client buy ten more?

FerrumBook matches a **10-lot** limit immediate-or-cancel (IOC) order against
**4 lots**. It cancels **6** and leaves **0** resting. What if the client acts
on the cancellation at 4 ms before it has credited the trade?

| Synthetic delivery | Fill received | Fill credited | Eager client plans | Guarded client plans |
| --- | ---: | ---: | ---: | ---: |
| A · In order | 1 ms | 2 ms | 6 | 6 |
| B · Late arrival | 6 ms | 7 ms | **10** | 6 |
| C · Queued for 5 ms | 1 ms | 7 ms | **10** | 6 |

Open **ioc.html** in the same download. Select **Case C**. Under **Try a tie**,
switch between **Fill first** and **Terminal first**. With a 2 ms queue delay,
both callbacks run at 4 ms. The eager client's plan changes from 6 to 10. [MarketReplay](https://github.com/ceeeeb-hao/MarketReplay)
checks the client's intended quantity against FerrumBook's fills.
Both reports work offline in English and Chinese. No orders are sent.

## Quick start

Use Git, Rust 1.85+ and a native linker. The core, CLI and examples use only
the Rust standard library. **Use `main` for IOC**. The [v0.0.1 tag](https://github.com/ceeeeb-hao/FerrumBook/tree/v0.0.1) predates it.

```sh
git clone --depth 1 https://github.com/ceeeeb-hao/FerrumBook.git
cd FerrumBook
cargo run --quiet --locked --offline -- --format html --out review.html
cargo run --quiet --locked --offline --example order_events -- target/ioc
```

- **`review.html`** compares two amendment policies. [Supply your own CSV](docs/review.md) or [try a deeper queue](docs/deep.csv). The one-lot probe runs on copies. The report includes every input, even when filtered.
- **`target/ioc/`** contains [nine delivery scenarios](examples/order_events.rs), including duplicates, missing fills and reconnects. [Build the second report and check all three consumers](docs/order-events.md) with the optional C++ tool. Use fresh output paths on reruns.

<details>
<summary><strong>Restart the book after the amendment</strong></summary>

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

</details>

## Embed the engine

Use a sibling Cargo application. Add the dependency to `Cargo.toml` and paste this shorter case into `src/main.rs`. Run `cargo run --offline`. To try `ReduceKeeps`, change the expected maker to **40**.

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

## Inside FerrumBook

| Component | What to inspect |
| --- | --- |
| [OrderBook](src/lib.rs) | Price-time matching, resting limit orders, limit IOC and full cancels for one instrument |
| [Session](docs/session.md) | Amendments, terminal orders and first receipts. Retry a command without emitting another trade |
| [Checkpoints](docs/snapshots.md) | Queue order and deduplication survive restore. Histories with IOC require format 2 |
| [Review CLI](docs/review.md) | Compare up to 512 CSV inputs in text, JSON or offline HTML. IOC uses the separate event exporter |

Prices and quantities are integer ticks and lots. The policies are illustrative.
Session history grows in memory. [Compatibility and limits](docs/compatibility.md).

## How do we know?

- **Same rule, independent implementation.** A [list-based model](docs/verification.md) checks 13,550 bounded histories per policy plus seeded runs. Run `cargo test --locked --offline`.
- **Another engine.** The optional Linux [MarketReplay comparison](adapters/marketreplay/README.md) shrinks an injected FIFO failure from 1,004 commands to three. This separate comparison excludes IOC, amendments and checkpoints.
- **Performance trade-off.** On one Xeon D-1548 at 10,000 orders per price, median random cancel and amendment latency fell **7.2%** and **9.5%** respectively. At depth 100, middle cancels got **4.6% slower**. [Measured results](bench/results/README.md) · [Reproduce](bench/README.md).

[Reproduce the checks](docs/evidence.md) · [Planned reader trial](docs/trial.md) · [MIT license](LICENSE) © 2026 ceeeeb-hao
