# Check FerrumBook with MarketReplay

Can a matching engine put the wrong seller first while every price level
still looks right? Run the same orders through MarketReplay's C++ reference
engine and a fresh FerrumBook process. The driver compares one observation
per input, including rejections and retries.

## Run one comparison

Use Linux, Rust 1.85+, Git, CMake 3.20+ and a C++20 compiler. Start at the
FerrumBook root. The following builds the optional peer and a pinned
[MarketReplay](https://github.com/ceeeeb-hao/MarketReplay/tree/60d336b28f6573696f26f19cbb2d4ab4ea210d62)
checkout under the ignored `target` directory. Skip the clone and set
`src` to an existing checkout of the same revision if you have one.

```sh
adapter=adapters/marketreplay
cargo build --release --locked --manifest-path "$adapter/Cargo.toml"
peer="$PWD/$adapter/target/release/ferrumbook-marketreplay"

src="$PWD/target/MarketReplay"
git clone https://github.com/ceeeeb-hao/MarketReplay.git "$src"
git -C "$src" checkout --detach 60d336b28f6573696f26f19cbb2d4ab4ea210d62
cmake -S "$src" -B "$src/build/release" -DCMAKE_BUILD_TYPE=Release
cmake --build "$src/build/release" --parallel
mr="$src/build/release/marketreplay"

"$mr" compare --input "$src/examples/fifo.jsonl" --adapter "$peer" --mode trades --batch-size 1
"$mr" compare --input "$src/examples/fifo.jsonl" --adapter "$peer" --mode full --batch-size 1
"$mr" explain --input "$adapter/cases/session.jsonl" --adapter "$peer" --format markdown
```

Both comparisons should return `match` for four commands with `candidate`
set to `external`. In the [14-command session](cases/session.jsonl),
command 4 buys four lots. A conflicting cancel reuses its command ID at
input 9. The real retry at input 10 must still show the original fill with
zero new trades. At input 14 the old rejection must survive even though
the target order now exists.

## What each comparison can see

| Mode | Observation after each input | Deliberate FIFO fault |
| --- | --- | --- |
| `aggregate` | Total lots at each price, best first | All four inputs match |
| `full` | Receipt, FIFO queues and numerically sorted active IDs | Input 3 changes `asks[0].order_id` from 40 to 30 |
| `trades` | New fills only, in execution order | Input 4 changes `trades[0].maker` from 40 to 30 |

The fault is a source edit in a temporary Rust build. Both sellers post at
100, order 40 before 30. After a four-lot buy, the faulty build moves 40's
remaining six lots behind 30. Both books still show 14 lots. A second buy
exposes the wrong maker. This case uses partial fills only. The separate
[amendment walkthrough](../../docs/review.md) exercises different rules.

## Repeat the acceptance run

Use the shell variables above, Python 3.9+ and a fresh output directory.
The first build fetches the locked adapter dependencies. The script rebuilds
both peers offline. Use trusted sources and executables, since the driver
starts a local process and the script runs tests from the checkout.

```sh
cargo test --locked --offline --manifest-path "$adapter/Cargo.toml"
python3 "$adapter/check.py" --source "$src" --cli "$mr" --out target/cross-check
```

- Runs four generated workloads with batches of up to 64, the session
  fixture, and seven upstream adapter suites including malformed responses,
  timeouts and restart from a confirmed prefix.
- Replays 32 seeds (42–73) per profile (`limit` and `retry`), at most 64
  events each. It checks input digests across `trades` and `full`. Each
  campaign retains its original logs and `summary.json`. A supported
  stable divergence requests automatic reduction.
- Builds a faulty peer outside the checkout. MarketReplay shrinks its
  1,004-command noisy history to inputs 201, 402 and 603 for `full`,
  plus 804 for `trades`. The script replays both reduced logs against
  both peers. Only the faulty build should diverge.
- Open `session.md` for the clean run and `fifo-fault.md` for the first
  queue and fill differences. Inspect `versions.json`, `*.argv.json`, raw output streams and
  `reduced-{full,trades}/manifest.json`. Only a completed run writes
  `passed.json`. The temporary executable is removed afterwards. Rerun
  the script to rebuild it. The output contains local paths.

To inspect the clean engine on a reduced input, run

```sh
"$mr" compare --adapter "$peer" --mode full --input target/cross-check/reduced-full/input.jsonl
```

## Protocol boundary

[Protocol 1](https://github.com/ceeeeb-hao/MarketReplay/blob/60d336b28f6573696f26f19cbb2d4ab4ea210d62/docs/adapter.md)
uses format 1 and session rules 0.2.0. One process owns one empty,
in-memory session (`reset=true`, `durable=false`). JSON travels over
stdin/stdout. Diagnostics go to stderr. IDs and quantities use canonical
decimal strings. Each LF-terminated frame can occupy at most 8 MiB.
Start with batch size 1 for the earliest difference. Larger batches
capture a separate view after each command. A failed batch terminates
the process without publishing a partial response.

| Scope | Support |
| --- | --- |
| Limit new, cancel, business rejections, retries and command conflicts | Compared against C++ |
| Bad sequence, time reversal, malformed frames, invalid decimals | Rejected as input or protocol errors |
| Native `amend_remaining` | Rejected. Cancel and resubmit would change identity and priority |
| Snapshot restore and durable effects | Outside the protocol. Restart replays input from scratch |

For `compare`, exit 0 indicates a match within the selected view, 1 a
valid difference, 2 an input or usage error and 3 a peer failure. Keep
the first differing field and the complete input together. These are
bounded correctness checks. JSON transport and book serialization make
this setup unsuitable for measuring matching throughput.
