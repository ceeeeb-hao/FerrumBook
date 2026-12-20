# Evidence index

[English](../README.md) · [简体中文](../README.zh-CN.md) · [Compatibility](compatibility.md)

Start with a [six-row synthetic input](priority.csv). Each check below answers a different question. A policy difference by itself is expected.

| Question | Evidence | Expected observation |
| --- | --- | --- |
| Which maker changes? | [Manual trace](priority.md) · [executable walkthrough](../examples/priority.rs) | Queue at 4, fresh trade at 6, equal final depth |
| Would the next buy expose it? | [Three cases](review.expected.json) · [JSON checks](../tests/check_reports.py) | In the deeper queue, five lots are insufficient and six distinguish the policies |
| Can the implementation disagree with the rule? | [Independent list model](../tests/verification/model.rs) · [coverage](verification.md) | Compare each policy separately. Three deliberately broken builds must fail at the intended observation |
| Is a replay a new effect? | [Session contract](session.md) · [tests](../tests/session.rs) | First receipt retained, zero new effects |
| Does a restart preserve both queue and receipt? | [Snapshot checks](snapshots.md) · [faults](../tests/check_recovery.py) | Catch creation-order sorting and a missing receipt separately |
| Can a second engine detect a FIFO fault? | [Linux adapter and reduction](../adapters/marketreplay/README.md) | On the separate injected case, queue differs at 3, trade at 4, depth agrees. No amendment coverage |
| Which workloads improved? | [47 cases](../bench/results/summary.csv) · [paired runs](../bench/results/runs.csv) · [costs](../bench/results/README.md) | Deep random operations improved on one CPU. Shallow middle cancels regressed. No throughput guarantee |

## Repeat locally

From the checkout root with Git, Rust, a linker and Python 3.10+, run these commands. Substitute `python` for `python3` on Windows as needed.

```sh
python3 tests/check_preview.py
cargo test --locked --offline
cargo test --locked --offline --release
cargo build --locked --offline --bin ferrumbook
python3 tests/check_reports.py
python3 tests/check_recovery.py
python3 tests/check_mutants.py
python3 bench/verify.py
```

The preview check exports **committed HEAD** into a temporary directory and starts with an empty Cargo home and build directory. It runs both homepages' shared commands, checks the checkpoint and renders the trial kits. A separate application imports the library using the printed path dependency. The remaining commands use the current checkout. Benchmark verification checks archived data. [Fresh measurements](../bench/README.md) and [cross-engine tests](../adapters/marketreplay/README.md) have separate prerequisites.

## Before a public preview

- Record the tested commit and toolchains. Run the checks above and the pinned C++ comparison. Inspect both report languages at desktop and narrow widths.
- [Run the independent trial](trial.md). Record wrong answers and missing evidence as well as completion times. Automated checks cannot establish whether the explanation helps readers.
- Review the distribution terms and dependency notices, repository visibility and name availability before publishing. The Rust core has no third-party crates. The optional peer uses [serde and serde_json](../adapters/marketreplay/Cargo.toml) with its own lockfile. MarketReplay is built separately. The examples and trial logs are synthetic. Screenshots show the local HTML report. No exchange feed or customer data is needed.
- Decide whether to ship a preview only after those reviews. This checklist does not authorize a tag, package upload or release.
