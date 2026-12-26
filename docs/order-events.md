# Ten requested, four filled. Why replace ten?

A seller rests 4 lots at 100. A limit IOC buys up to 10 at 100. In one
command FerrumBook fills 4 and cancels 6. **No bid rests.** A client that
counts trade details can still intend 10 more if it acts on cancellation
before crediting the fill. You can inspect this without a venue connection.

## Generate the inputs

```sh
cargo run --offline --locked --example order_events -- target/ioc
```

Use a fresh directory. The [example](../examples/order_events.rs) needs only
the standard library. Each scenario has a `case.json` manifest, `events.jsonl`
deliveries and `schedule.jsonl` choices for MarketReplay `order-events/1`.
Only the checker sees the complete facts. Times are virtual milliseconds.
The example does not produce expected decisions, simulate a real network
or submit a replacement.

| Directory | Detail receipt → start → credit | What changes |
| --- | --- | --- |
| A | 1 → 1 → 2 | Detail before terminal |
| B | 6 → 6 → 7 | Late receipt |
| C | 1 → 6 → 7 | Five milliseconds in the ready queue |
| duplicate | 1 → 1 → 2, repeated at 3 | Same trade and terminal delivered twice |
| lost | No detail | Timer at 8 while the fill remains a fact |
| reconnect | 6 → 6 → 7, repeated at 8 | Recover, retry, replay the terminal at 5 and redeliver the fill on a new channel |
| split | Two credits at 2 | Makers of 1 and 3 lots, equal-time choices in FIFO order |
| empty | No trade | Zero cumulative, cancel all 10 immediately |
| full | 1 → 1 → 2 | Fill all 10 against a 12-lot seller, cancel zero |

All scenarios use a terminal at 4. A, B and C share the same facts.
In this one-order example, a trade key is the original result sequence
and zero-based fill index within the order namespace. Reconnect restores
the session and retries the command at a fresh sequence. Deliveries have
distinct IDs, but the historical trade stays `2-0`. Inspect `new_trades()`
and `newly_cancelled()` for incremental accounting. The example deliberately
uses `result` to model retransmission of the historical receipt.

## Check with MarketReplay

To skip compilation, [download the bilingual reports](https://github.com/ceeeeb-hao/FerrumBook/raw/refs/heads/main/docs/ferrumbook-demo.zip)
and open `ioc.html`. In case C, use **Try a tie** to set the queue delay to 2 ms. The
trade and terminal callbacks tie at 4 ms. Try both orders. The eager client
plans 6 lots with the fill first and 10 with the terminal first.

To reproduce the comparison, run the following from FerrumBook after
generating the inputs above. This uses the [MarketReplay build prerequisites](https://github.com/ceeeeb-hao/MarketReplay/blob/0a828f8c75b362465654f09a33a4e0e03e002f60/docs/build.md)
and a single-configuration CMake generator. For an existing checkout,
skip the clone and use the same revision in a separate worktree.

```sh
src=../MarketReplay
git clone https://github.com/ceeeeb-hao/MarketReplay.git "$src"
git -C "$src" switch --detach 0a828f8c75b362465654f09a33a4e0e03e002f60
cmake -S "$src" -B "$src/build/release" -DCMAKE_BUILD_TYPE=Release
cmake --build "$src/build/release" --target marketreplay --parallel 4
mr="$src/build/release/marketreplay"
"$mr" race report --case target/ioc/B --compare target/ioc/C --dir target/ioc-review
```

Open `target/ioc-review/report.html`. The default replay of C below
deliberately exposes the issue and exits 1. The guarded replay exits 0.
Run each command separately.

```sh
"$mr" race replay --case target/ioc/C
"$mr" race replay --case target/ioc/C --consumer guarded/1
python3 tests/check_order_events.py --source "$src" --cli "$mr" --out target/ioc-check
python3 tools/package_demo.py --cli "$mr" --check
```

The last command rebuilds both HTML reports in a temporary directory and
compares their bytes with the [download](ferrumbook-demo.zip). Maintainers
can omit `--check` to refresh the archive with the pinned renderer.

The [independent driver](../tests/check_order_events.py) generates fresh inputs,
checks their facts against hand calculations and runs nine cases through
three consumers. It reads the original A/B/C expectations from MarketReplay,
checks per-action evidence, and saves inputs, reports, Git revisions, working
tree flags and hashes in the new output directory. An expected finding is
a passing test only when the driver sees the intended violation and exit code.

* Eager B and C publish too early (Q3) and intend four excess lots (Q4).
  The guarded policy waits three additional milliseconds and intends six.
* The cautious strategy can block replacement even though Q3 fails.
* With a lost detail the guard enters reconciliation. Normal publication
  remains inconclusive. An unexecuted intent cannot establish an actual fill.

The [legacy adapter](../adapters/marketreplay/README.md) retains protocol 1
for ordinary limit orders and cancels. The new file exchange does not
extend that protocol. See [session semantics](session.md) and the
[checkpoint migration table](snapshots.md).
