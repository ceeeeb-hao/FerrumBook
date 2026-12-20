# Where does faster lookup help?

The largest gain came from repeatedly targeting the last order.
Picking a random resting order gave a smaller, repeatable benefit
at depths 1,000 and 10,000. The middle of a 100-order level regressed.

[Run it](../README.md) · [Environment and input checks](environment.json) ·
[All 47 cases](summary.csv) · [Individual runs](runs.csv) · [Allocation counts](memory.csv)

## Experiment

Compared [e94d846](https://github.com/ceeeeb-hao/FerrumBook/commit/e94d8468d603070929954b6c33a65ec95f725ad7)
with [1dc12bd](https://github.com/ceeeeb-hao/FerrumBook/commit/1dc12bd0c31cbd61f25a7979c49c77c41c951e6d).
Both used Rust 1.85.0, optimization level 3, one codegen unit, Linux x86-64,
Xeon D-1548 logical CPU 3 and the schedutil governor. CPU affinity did not
reserve the physical core. Each side ran in six fresh processes alternating
which went first. All 37 session workloads matched before timing.

The table shows medians of six per-run percentiles in nanoseconds.
Change is the median paired p50 change. Each row uses 10,000 targets per
run, seed 42. Timer p50 was 24 ns for each build. Calibrate on your own
hardware before applying these numbers.

| Target | Depth | p50 before → after | p99 before → after | Change | Faster pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cancel random | 10 | 251 → 252.5 | 363.5 → 370 | 0.0% | 1/6 |
| Cancel middle | 100 | 281 → 294.5 | 407 → 413 | +4.6% | 1/6 |
| Cancel random | 1,000 | 714 → 661 | 903 → 818 | −7.5% | 6/6 |
| Amend random | 1,000 | 742 → 647 | 947 → 777.5 | −12.9% | 6/6 |
| Cancel head | 10,000 | 286.5 → 282 | 632.5 → 625 | −2.1% | 4/6 |
| Cancel middle | 10,000 | 5,971.5 → 5,646.5 | 6,737 → 6,384 | −5.6% | 5/6 |
| Cancel tail | 10,000 | 5,855.5 → 234.5 | 6,559.5 → 424 | −96.0% | 6/6 |
| Amend tail | 10,000 | 6,220 → 218.5 | 6,702 → 289.5 | −96.5% | 6/6 |
| Cancel random | 10,000 | 5,591.5 → 5,187 | 6,360.5 → 6,055.5 | −7.2% | 6/6 |
| Amend random | 10,000 | 5,689 → 5,153 | 6,435 → 5,956 | −9.5% | 6/6 |

After choosing the implementation we repeated the run with
[seed 20261220](holdout.json). At depth 10,000 both random cases again
improved in six of six pairs, by 7.3% and 9.4% respectively.
The middle cancellation at depth 100 was 5.3% slower on that run.
See the [second summary](holdout.csv). Only the random cases change their
input sequence with the seed. No claim of universal improvement follows.

### What changed

In a preliminary low-level experiment, 350,000 cancellations of the last
seller each followed by a replacement kept depth at 10,000. Of 291
in-process instruction samples, 286 mapped to the inlined
`OrderBook::position` search (glibc `profil` and `addr2line -i`).
This diagnostic isolates a worst case. The table measures the complete
`Session::process` call separately.

- [Endpoint checks and slice search](endpoints.csv), commit `d4c8ef4`,
  removed the scan for the last order. Random cancel p50 at depth 10,000
  changed by +0.6%.
- [Eight-ID blocks](blocks.csv), commit `459b45f`, reduced random cancel
  p50 there by 7.6%, but raised it by 4.0% at depth 10.
- The selected version keeps scalar interior search below 128 orders
  and checks blocks in each physical slice on deeper levels. The cutoff
  is a heuristic between tested depths. The code never sorts by ID,
  swaps peers, or maintains a second position index. Both interior search
  and shifting a deque after removal remain linear in the worst case.

### Throughput and tails

At depth 10,000, random cancel **plus refill** went from 398k to 416k
commands/s in the throughput pass, counting two commands per cycle.
Random amendments went from 217k to 238k commands/s. Including setup
and teardown, the corresponding rates were 349k → 364k and 194k → 211k.
Throughput comes from a separate loop with no per-command timer. The
slowest observed random cancellation still took 2.07 ms for the candidate.
No latency bound is implied.

A 100-level sweep produced 100 fills per taker. Candidate taker p50 was
14.71 µs, or about 147 ns per fill. A fresh unknown-order cancellation
took 133 ns at p50 versus 64 ns for a retry of the original rejection.
These controls showed little change between revisions.

### Memory and work outside matching

The [million-delivery experiment](history.csv) gave identical allocation
counts and retained byte totals for both builds across six pairs. At a
million deliveries, distinct rejected commands retained 182,760,464
bytes. A million deliveries of the same rejection retained 292 bytes.
Alternating new orders and cancels retained 334,804,572 bytes even with
an empty final book. The session retains terminal orders and first results.

The 37 workloads are measured separately. At depth 1,000, head cancel
plus refill retained 259.20 versus 261.76 bytes per command at the median.
Both builds exhibited both values across runs. These are allocator request
sizes. Table growth and randomized hashing affect them. No per-order
fields were added.

For the six-input, two-policy example, candidate p50 was 2.87 µs with
no additional observer, 3.16 µs retaining receipt clones, 28.93 µs for
rendering alone and 41.25 µs for the full HTML review. For 1,000 open
orders, snapshot export was 1.42 ms, checked restore 2.03 ms and
write plus data sync 2.84 ms. Snapshot p99 is withheld because each
run had only 100 samples. These phases are outside the matching loop.
