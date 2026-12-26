# Recover queue priority and first results

In the [six inputs](priority.csv), seller 40 arrived before 30. After a
partial fill, seller 40 reduces its remaining lots from six to four.
Under `ChangeRequeues`, seller 30 now comes first. Both possible queues
show twelve lots at 100. Check the next receipt and the next fill.

## Two processes, one checkpoint

Use a new file for `save`. The example refuses to overwrite an existing
file. The second command only submits inputs 5 and 6 to the loaded session.

```sh
cargo run --quiet --locked --offline --example recovery -- save target/after-four.fb
cargo run --quiet --locked --offline --example recovery -- resume target/after-four.fb
```

| Observation | Correct recovery | Reordered by creation | Missing command 4 |
| --- | --- | --- | --- |
| Queue immediately after loading | 30 then 40 | 40 then 30 | 30 then 40 |
| Input 5, original sequence | 4 | 4 | 5 |
| Input 5, replayed | true | true | false |
| Input 6, maker | 30 | 40 | 30 |

The last column is easy to miss. A second request for four remaining
lots already equals the current quantity. Executing it again creates a
fresh no-op decision. Only the original receipt can identify the retry.

## Library contract

[Session API and Rust example](session.md#checkpoint-a-session)

- Capture `session.snapshot()` between calls to `process`. The returned
  `Vec<u8>` is independent of future changes. Keep those bytes verbatim.
- `Session::from_snapshot(&bytes, id, policy)` constructs a new instance.
  `session.restore(&bytes)` applies the same checks to an existing one.
  An error leaves the receiving instance unchanged. A successful restore
  replaces all its previous state, even if the checkpoint is older.
- The caller supplies the expected session namespace and policy. Both
  default constructors use ID zero. Use a separate application ID for
  each instrument and run that must never share checkpoints.
- Resume with the next consecutive sequence and a logical time at least
  as large as the saved clock. Earlier command IDs keep their first
  results, including rejections. A retry has no fresh effects.
- File storage belongs to the caller. The example uses `create_new` and
  `write_all`. A partial file is possible on I/O failure. There is no WAL,
  power-loss guarantee, delivery acknowledgement or external deduplication.

## Read and write matrix

| History | Automatic `snapshot()` | `snapshot_v1()` | v0.0.1 reader | Current reader |
| --- | --- | --- | --- | --- |
| No stored IOC | FB 1 1, identical bytes | Same | Reads | Reads |
| Any first IOC command, accepted or rejected | FB 2 2 | UnsupportedVersion | Rejects | Reads |

The two numbers are the file format and session rules. Format 2 adds
`C seq command_id ioc id side price lots`. A single result records fills and
cancelled lots. The [frozen IOC checkpoint](../tests/fixtures/ioc-v2.fb)
has no resting rows. The amendment table remains at revision 1.
The loader rejects unknown or mixed versions, IOC in a v1 file, and
noncanonical v2 histories without IOC. Loading a v1 checkpoint and processing
an IOC upgrades the next capture. A conflict never replaces a stored command.
Dropping the operation during export would change how retries are classified.

## What is in format 1?

Inspect the [portable input-4 fixture](../tests/fixtures/requeue-v1.fb).
The encoding uses ASCII, single spaces, decimal integers and LF, including
the last line. Sides are `B` and `S`. The format revision and the rule
revision are independent. All quantities are integer lots, prices are ticks.

| Row | Fields after the tag |
| --- | --- |
| `FB` | format, rule revision, session ID, policy (`keep` or `requeue`), last sequence, time in microseconds, number of first commands |
| `C` | first sequence, command ID, then `new id side price lots`, `amend id remaining` or `cancel id` |
| `R` | original sequence, outcome, remaining, cancelled, number of fills |
| `T` | maker, taker, price, quantity in execution order |
| `A` | sequence, command ID, order ID, old and new remaining, old priority pair, new priority pair, decision |
| `O` | order ID, side, price, original quantity, creation sequence, last priority pair, cumulative increases, reductions, fills, cancelled and remaining lots |
| `Q` | side, price, order ID and remaining lots, one row per resting order |
| `CRC` | eight lowercase hexadecimal digits of CRC-32/ISO-HDLC over the preceding bytes |

First commands are sorted by execution sequence. Results follow in the
same order, each with its fills or accepted amendment. Priorities are
pairs of sequence and command ID. `0 0` means the order never rested.
`O` rows include closed orders and use ascending numeric IDs. Their state
is derived from the quantities. Cumulative changes and fills retain i128
precision. Queue rows list buys then sells, ascending price on each side
and FIFO within each price. The active lookup index is rebuilt.

## Validation and cost

The loader checks the envelope and reconstructs a temporary session by
applying each distinct command once at its recorded sequence. It never
executes the missing retry or conflict deliveries and never publishes
historical effects. Only the final logical clock is needed for continuation.
The reconstructed receipts, priorities, balances, terminal orders and
queues must reproduce the complete canonical body byte for byte. A second
check verifies the active index, queue order, remaining lots and uncrossed
book before replacement.

This design trades load time for validation. Capture sorts first commands
and order IDs. Loading includes the cost of matching the distinct commands
and re-encoding their state. Both history and temporary memory grow with
the session. Use trusted files and enforce application size limits. The
checksum detects accidental corruption. It provides no authentication or
freshness. Retain the original log to explain every delivery or to verify
which checkpoint belongs to a particular prefix.

## Repeat the checks

```sh
cargo test --offline --locked --test recovery
cargo test --offline --locked --test verification checkpointed_histories
python3 tests/check_recovery.py
```

- Compare both policies separately at every cut from 0 through 6, including
  immediately after loading. Replay the complete suffix and check active
  queues, terminal state, original receipts and new effects. On independent
  copies, cancel active orders, retry commands and reuse closed IDs.
- Keep an independent list-based model running through six seeded histories
  of 384 deliveries per policy. Restart the Rust session seven times per
  history, including after the final input.
- Check a frozen file, every truncation boundary and a single bit flip at
  every byte position. The Python check also recomputes valid checksums
  for 18 invalid edits. Two temporary Rust builds then deliberately corrupt
  the reconstructed state after validation to demonstrate the table above.
  No fault switch is included in the library.

All checks use native Rust sessions. MarketReplay protocol 1 has no
native amendment or checkpoint operation.
