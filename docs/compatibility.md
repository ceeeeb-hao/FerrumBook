# Compatibility and boundaries

[English](../README.md) · [简体中文](../README.zh-CN.md) · [Reproduction checks](evidence.md)

Pin a Git revision when exchanging a report, a fixture or a bug reproduction. The package version alone cannot distinguish development builds. These versions move independently.

| Surface | Current contract | Where to check |
| --- | --- | --- |
| Rust API | `ferrumbook-core` 0.0.1, edition 2021, local path or pinned Git dependency. No crates.io package, stable API or ABI promised. | [Manifest](../Cargo.toml) · [Session](session.md) |
| Matching | Session rules 2 add limit IOC. Amendment rules remain at 1. `ReduceKeeps` preserves priority on reduction. `ChangeRequeues` sends reductions to the tail. Both requeue increases. | [IOC](order-events.md) · [Priority](priority.md) |
| Input | `priority-csv-v1`, empty book, 1–512 sequential deliveries, zero logical time. The cap applies to the review CLI. | [CSV and CLI](review.md) |
| Output | JSON schema 1, IDs, prices and lot counts are decimal strings. HTML embeds that JSON. Use JSON for automation. Text and page layout can change. | [Expected observations](review.expected.json) |
| Checkpoint | Read 1/1 and 2/2. The first stored IOC requires 2/2, including a business rejection. Restore still checks ID and policy. | [Read/write matrix](snapshots.md) · [v1](../tests/fixtures/requeue-v1.fb) · [v2](../tests/fixtures/ioc-v2.fb) |
| Order events | Optional `order_events` example writes synthetic `order-events/1` directories. Separate from CSV review and adapter protocol 1. | [Replay and checks](order-events.md) |
| Optional C++ comparison | MarketReplay format 1, session rules 0.2.0, [pinned revision](https://github.com/ceeeeb-hao/MarketReplay/tree/60d336b28f6573696f26f19cbb2d4ab4ea210d62). Limit orders, cancels, rejections and retries only. | [Adapter](../adapters/marketreplay/README.md) |

## Running it

**Source migration.** `Command::Ioc` adds a variant. Update exhaustive matches
when moving from v0.0.1. Never silently treat it as `New`. Consumers restricted
to protocol 1 should reject it. Existing `New`, `Execution` and receipt fields
retain their original meaning. `SNAPSHOT_VERSION` is the highest supported
format, not a guarantee about every file header.

- **Core, CLI and examples.** Rust 1.85.0 and a working native linker on x86-64 Linux (Ubuntu 24.04) and Windows (GNU toolchain) are the test targets. No registry downloads. Other compiler versions, MSVC and other architectures need their own checks.
- **Review.** Open the file with JavaScript enabled. Use the language switch in the header. The report embeds every input even when filtered. Share only data you can disclose.
- **Extra checks.** The preview check uses Git and Python 3.10+ with its standard library. Linux integration adds CMake, a C++20 compiler and the adapter's separate [locked dependencies](../adapters/marketreplay/Cargo.lock). Cache these before running the adapter offline.

## Where the model stops

- One writer, one instrument, price then FIFO at the resting price. Positive integer ticks and lots. The two amendment rules are illustrative. Aggregated depth cannot identify makers or reconstruct venue priority. No live trading, accounting, fees or network feed.
- `OrderBook` rejects duplicate active IDs. `Session` reserves accepted order IDs for its lifetime. A repeated command ID with identical fields returns its first result. Changed fields conflict. Use fresh effects for downstream accounting. This does not deduplicate external deliveries.
- Session memory grows with history. Middle-of-queue lookup can still take linear time. Storing every queue in a review can require quadratic space. The synthetic probe tests one buy at the shared best ask within a cap. A negative result cannot prove equivalence.
- Use trusted snapshots and keep the input log. Restore replays first commands to check state. The caller controls size limits, checkpoint selection and durable storage. A valid earlier snapshot can roll the session back. No write-ahead log, automatic failover or durability guarantee.

When changing a rule, retain a short before/after case. When changing a file format, keep the old fixture and explicitly test either migration or rejection. Do not silently reinterpret old histories.
