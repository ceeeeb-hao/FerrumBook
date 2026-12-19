# Review a queue-policy change

The CLI replays a small order history from an empty book under the two
[version 1 policies](priority.md). It runs locally with no server, registry
access, browser extension or external assets. Build once from the root.

```sh
cargo build --offline --locked --bin ferrumbook
cargo run --offline --locked -- --order 40
cargo run --offline --locked -- --format html --out review.html
cargo run --offline --locked -- docs/deep.csv --max-lots 5 --format json
```

Open the HTML locally. Select a sequence to inspect both queues after that
input. Expand the prior queues to see what moved. Each order block shows
the remaining lots and the sequence and command that acquired its position.
Blocks have a minimum readable width. Use the numeric labels for exact lots.

Selecting an order narrows the timeline to its commands, fills as maker
and changes of rank within its price level. It can move without submitting
a command. The headline and the separate hypothetical trade always refer
to the full run and the chosen prefix. The initial selection jumps to the
first queue split when available.

## Three experiments

| Input | Additional arguments | Expected recorded difference | Synthetic buy |
| --- | --- | --- | --- |
| [priority.csv](priority.csv), also embedded | none | Queue at 4, fill at 6 | 1 lot selects 40 vs 30 |
| [deep.csv](deep.csv) | none | Queue at 4, no different recorded fill | 5 to 90 on both sides, then 1 to 40 vs 30 |
| [deep.csv](deep.csv) | `--max-lots 5` | Same as above | Only 90 receives fills. Insufficient evidence for larger quantities |

The probe rebuilds the same prefix twice and reserves all original order
and command IDs, including the suffix. It submits one new buy to each
copy at the **shared best ask**. Neither copy feeds the recorded timeline.
The command and order IDs both use `probe.id` in their separate namespaces.

At a fixed price each maker occupies one consecutive run. When maker IDs
match, the smaller of the two remaining quantities is a common prefix.
After that run, either both advance or one side changes maker first. Test
the first lot beyond the matching prefix, clipped to the cap. The engine
must produce different ordered fills to report `minimum_witness`.
Minimality applies only to this one-buy, one-price, positive-integer search.
A matching result yields `no_difference_within_bound`. A missing or unequal
best ask yields `no_common_best_ask`. No claim extends to real venue fills.

## CLI

| Option | Behavior |
| --- | --- |
| Positional CSV | Defaults to the embedded six-command case |
| `--order ID` | Focus the HTML or text timeline. JSON keeps all frames and records the focus |
| `--after SEQ` | Choose the probe prefix. Defaults to the first queue split or the last input |
| `--max-lots N` | Positive signed 64-bit cap, default 100 |
| `--format text\|json\|html` | Default text. HTML contains the same JSON as the machine report |
| `--out FILE` | Create a new file, never overwrite. Default stdout |
| `--no-trace` | Only run the two sessions. Skip the trace, comparison and probe. May be used with a path and `--out` |

Success exits 0 even when policies differ. Invalid input, incompatible
options or output errors exit 2 with a diagnostic on stderr. Reports
contain the entire supplied history, even with an order filter.

## Input and JSON v1

Use the exact UTF-8 [CSV header](priority.csv). Supply 1–512 contiguous
sequences starting at 1. The time of each input is zero. Use unsigned
64-bit IDs. Enter unquoted integers without spaces. Leave unused cells
empty. A cancellation of order 40 at input 7 could read `7,7,cancel,40,,,,`.
Use `new` with `buy` or `sell`, price and quantity, or `amend_remaining`
with only a target remainder. Nonpositive amounts are business rejections.
Aggregate depth lacks maker identity and cannot be replayed. The trace
stores all post-command queues and may grow quadratically in input length.

- `firstState` compares resting orders including priority stamps.
  `firstQueue` compares side, price, ordered IDs and quantities. A lone
  order can change its priority stamp without moving past another order.
  `firstTrade` compares fresh ordered trades, excluding replayed fills.
  Absent observations are null.
- `policy_difference` identifies a split at the declared reduction decision.
  `investigate` flags an unexplained split. `no_observed_difference` only
  describes the observed trace. This tool compares two policies on one
  engine and cannot certify either implementation independently.
- `frames` contains the original command fields and both post-command views.
  Use `source` to find the original receipt. `affected` lists order IDs for
  the timeline filter. `probe` is independent of `frames`.
- IDs, quantities and prices are decimal strings for lossless conversion.
  Bounded sequence positions are numbers. The engine field is the Cargo
  package version. Record the Git commit alongside reports for comparisons.

[Expected outcomes](review.expected.json) cover all three experiments.
To check them with Python 3 from the root, run `python3 tests/check_reports.py`
after building the debug binary. Python is optional for normal use.
