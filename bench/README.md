# Measuring order lookup

[Measurements and trade-offs](results/README.md) · [Rust workloads](cases.rs) · [Driver](run.py)

Use the same workload generator, host, compiler, CPU and flags for both
commits. Start with the correctness suite. The measurement driver builds
trusted local revisions from Git archives in a temporary directory.
Uncommitted library edits are excluded. The harness comes from the current
checkout so that a revision predating the benchmark can be measured too.

## Reproduce on Linux

Requires Python 3.11+, Git, tar, GNU stat, Rust 1.85+ and a native linker.
Choose a free allowed logical CPU, preferably with an idle SMT sibling.
The example uses CPU 3. Use a new output directory on every run. The
checkpoint I/O test writes in the system temporary directory. Set `TMPDIR`
explicitly to choose its filesystem.

```sh
cargo test --locked --offline --release
python3 bench/run.py --baseline e94d8468d603070929954b6c33a65ec95f725ad7 \
  --candidate 1dc12bd0c31cbd61f25a7979c49c77c41c951e6d --cpu 3 \
  --rounds 6 --cycles 10000 --seed 42 --out target/paired
```

For a quick functionality check, use `--rounds 1 --cycles 100`. For new
experiments use `--candidate HEAD` after committing the change. The driver
uses a fresh process for each side of each pair. It alternates AB and BA.
Each process runs the cases in the same order. Affinity is inherited by
both executables. The CPU remains available to the OS and other processes.
Rust hash tables retain their normal per-process randomized layouts.

## What is measured

All queue cases use `Session::process` with `ChangeRequeues`, one writer,
one instrument, logical time zero, no external observer and fresh command
IDs. Setup and measurement inputs are generated in advance. A separate
preflight checks outcomes, retries, fill counts and final depths. The
driver requires matching canonical snapshot digests across the revisions
before it times either side. This covers first decisions, maker identities,
watermarks and the complete final book. The independent model and
[deep queue tests](../tests/deep_queue.rs) check additional states.

| Case | Timed target | Other work in the throughput pass |
| --- | --- | --- |
| `cancel` | Remove the whole order | Post one replacement at the tail |
| `amend` | Increase remaining lots and acquire a new priority | None |
| `sweep-1`, `sweep-100` | One buy crossing 1 or 100 distinct price levels | Post one seller per level |
| `reject` | Cancel an unknown ID using a fresh command ID | None |
| `retry` | Replay the same rejected command | None |
| `post` | Add a new one-lot sell at the same price | None |

Start with 10, 100, 1,000 or 10,000 one-lot sellers at price 100.
Select index 0, `depth / 2`, the last index, or a deterministic uniform
draw from the current queue. Both revisions use identical draws. A tail
amendment repeatedly targets the same newest seller. A middle operation
moves other orders in the deque. The tail case isolates a favorable
lookup pattern. Use the random cases to study broader effects.

### Separate passes

1. Warm a disposable session for up to 1,024 cycles per case. For the
   throughput pass use a new session. Time one loop over all measured
   commands including receipt drops. `commands_s` excludes setup and final
   session destruction. `inclusive_s` is also commands per second and
   includes preload and teardown. Neither includes input generation, warm-up,
   process startup or file output. A cancel cycle counts **two** commands.
2. Use a fresh session for target latencies. Time only the call until its
   receipt becomes available. Refill messages and dropping the receipt are
   outside the interval. Each target uses `Instant`. The `clock` row estimates
   the timer floor, which is not subtracted. Sweep samples count takers.
   Dividing their median by the fill count gives amortized time per fill.
3. A separately compiled [allocator meter](memory.rs) counts successful heap
   requests, cumulative requested bytes and net live bytes over the same
   measured commands, excluding setup and inputs. The counter uses the
   system allocator and charges a resize as allocate/copy/free. Its unsafe
   allocator interface and atomic counters are absent from the library
   and timing binary. Net bytes include spare table capacity. They differ
   from process RSS and peak memory.
4. Time the six-input review separately with both policies, without extra
   recording, with retained receipt clones, and with the full HTML review
   including the probe. `render-only` starts from a prepared report and probe.
   Snapshot samples use 1,000 open buys. Measure cloning the encoded bytes,
   exporting state, validating and rebuilding, rewriting an existing file
   with `sync_data` and reading a warm file separately. Each extra case
   gets five warm-ups. I/O here does not measure crash durability.

### Outputs

- `environment.json` records Git IDs, harness digests, compiler, CPU,
  governor, seed, filesystem and all preflight digests.
- `runs.csv` and `memory.csv` retain every round. Each `.ns` file contains
  unsigned 64-bit little-endian target times in arrival order.
- `summary.csv` reports the median of per-run statistics and the worst
  observed sample. Percentiles use nearest rank within each run. The p99
  column is empty below 1,000 samples. `p50_change_pct` is the median
  of 100 × (candidate p50 / baseline p50 − 1) within pairs. Negative means
  less time. `faster_pairs` counts strictly lower p50 values. No outliers
  are discarded. The min/max of run medians show variation.

Run `python3 bench/verify.py` to rebuild the published summary in a
temporary directory and compare it byte for byte. Pass a local run
directory, for example `python3 bench/verify.py target/paired`, to also
recompute quantiles and maxima from every raw sample file. Use the same
harness revision as the run. The verifier checks its source digests.

## Long sessions

The standalone memory experiment keeps one session per case until the
millionth delivery. It reads counters after dropping each sampled receipt.
Each `post-cancel` pair closes a fresh ID and keeps its terminal history.

```sh
cargo build --release --locked --offline --lib
rustc --edition=2021 -Copt-level=3 -Ccodegen-units=1 bench/history/main.rs \
  --extern ferrumbook_core=target/release/libferrumbook_core.rlib -o target/history
target/history
```

Use the same compiler and allocator when comparing memory. Hash table
growth occurs in steps, so extrapolating a short run to a million inputs
can give a misleading answer.
