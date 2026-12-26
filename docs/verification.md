# Checking one policy against a second implementation

A [queue review](review.md) shows how two policies differ. These tests
instead hold the policy fixed and compare the production session with a
small specification after every input. Everything lives under `tests/`.

## Run the checks

From the repository root, run the Rust suite with the existing toolchain.
No network access or external data is needed.

```sh
cargo test --offline --locked --test verification -- --nocapture
```

To check that three known mistakes actually break the comparison, run
the optional Python 3 script. It uses the standard library and Cargo.

```sh
python3 tests/check_mutants.py
```

The script builds four fresh temporary copies. A clean copy must pass.
For each changed copy the intended Rust test must fail at the specified
field and input, including the expected CSV prefix. A broken build, zero
selected tests or a different failure fails the script. No fault switches
are compiled into the shipped engine.

| Deliberate change in a temporary copy | First differing input | Evidence |
| --- | ---: | --- |
| Send a partially filled maker to the tail | 3 | Sell queue at 100 starts with 30 instead of 40. Both still contain 14 lots |
| Treat the amendment as a target total | 4 | Subtracting the four filled lots from the target of four leaves zero instead of four |
| Emit an earlier fill again on retry | 8 | Command 3 returns the original four-lot fill. Its new trade list must be empty |

The control uses the [six inputs](priority.csv), then retries command 4 at
input 7 and command 3 at input 8. A fault stops at the first mismatch
under ReduceKeeps. The normal comparison runs both policies.

## How the specification stays independent

The [model](../tests/verification/model.rs) holds one arrival list for
both sides and all prices. It scans all active orders for each fill and
keeps the first maker at an equal price. A requeue physically moves an ID
to the end. Recorded priority stamps never choose the winner. Leaves are
stored and updated directly, independently of the core's cumulative
quantity calculation.

The implementations share Rust input and result value types. The model
does not invoke the production book, session, amendment policy function,
receipt methods, parser or report generator. Its own history decides
whether to replay a command, reject a conflict or apply a new operation.

The [comparison](../tests/verification/check.rs) checks the delivery
sequence, outcome, original receipt, maker and taker IDs, trade order,
price, quantity, cancellation and amendment effects. It compares both
best prices, all submitted price levels, FIFO order, terminal statuses,
priority and cumulative totals. At the end it revisits saved receipts
and the per-order amendment history.

Separate assertions check that the spread stays uncrossed, each resting
ID appears once, fills have unique execution-sequence/index pairs, and
new volume equals cumulative fills on each side. Original quantity plus
increases must equal fills plus reductions, cancellations and open lots.

## What is covered

- [Hand-calculated cases](../tests/verification/main.rs) cover the
  six-input example with late retries, a shared five-lot queue head,
  increases, cancellation, conflicting commands, rejected retries, closed
  IDs and integer boundaries.
- [Short histories](../tests/verification/generate.rs) use prices 99 and
  100, sizes 1 and 2, both sides and up to three active orders. At each
  position the generator can submit a fresh ID, cancel a live order or
  set its remaining quantity. At capacity only crossing submissions are
  allowed. Decreasing order IDs make accidental ID sorting visible.
  Sequences and command IDs are fresh. Logical time stays at zero.
- Six reproducible 384-input histories use xorshift64 with seeds `1`, `42`,
  `20261219`, `0xfeed_beef`, `0x5eed_0011` and `u64::MAX`. A ReduceKeeps
  model biases selection toward active orders. Both policy runs receive
  the same commands, including invalid orders, duplicates, retries,
  conflicts and multi-maker sweeps.
- A separate [mixed IOC test](../tests/verification/generate.rs) converts
  submissions whose order ID is divisible by three to limit IOC, including
  retries. For both policies and each seed it also exercises checkpoint
  restore at inputs 1, 31, 97, 193, 257, 383 and 384.

| Length | 1 | 2 | 3 | 4 | Total per policy |
| --- | ---: | ---: | ---: | ---: | ---: |
| Short histories | 8 | 88 | 1,028 | 12,426 | 13,550 |

Counts include shorter prefixes as their own histories. They do not
measure distinct states or cover every possible session. A shared
misinterpretation of a rule can still pass. No outside venue, persistent
recovery or C++ engine is tested here.

## Revisit a mismatch

Look for the field, policy, input sequence and case or seed in the test
failure. Copy the CSV header and following numbered rows into `failure.csv`.
Keep the prefix intact, including repeated command IDs. If it contains
`ioc`, rerun `cargo test --locked --offline --test verification mixed_ioc_histories_with_restarts -- --nocapture`
with the reported seed in the corpus. The diagnostic `ioc` rows are outside
the review CSV format. For prefixes without IOC, run the review directly.

```sh
cargo run --offline --locked -- failure.csv --format html --out failure.html
```

The review shows both production policies for those inputs. The expected
and actual values in the Rust failure are the evidence for the model
comparison. The clean executable will not reproduce a temporary code
mutation once the script removes the scratch copy.

## Independent C++ comparison

The optional [MarketReplay check](../adapters/marketreplay/README.md) runs
the partial-fill mutation through a separate Linux process. It checks
whether a queue error becomes visible before the first incorrect fill.
The full receipt also distinguishes new effects from historical results.
Use the Rust checks above for native amendments and policy comparisons.
