"""Recompute the table from the CSVs. Also check raw samples for local runs."""

import csv
import json
from pathlib import Path
import struct
import sys
import tempfile

sys.dont_write_bytecode = True
import run


def read(path):
    with path.open(newline="") as file:
        for row in csv.DictReader(file):
            yield {key: (value if key in ("side", "case") or not value else
                         float(value) if key == "p50_ns_per_fill" else int(value))
                   for key, value in row.items()}


def check(folder, raw):
    env = json.loads((folder / "environment.json").read_text())
    for name, digest in env["harness"].items():
        assert run.digest(run.HERE / name) == digest, f"harness changed: {name}"
    commands = set(env["checkpoints"])
    assert len(commands) == 37
    extras = {"clock", "review-off", "review-decisions", "render-only", "review-html",
              "snapshot-copy", "snapshot-export", "snapshot-restore",
              "snapshot-write-sync", "snapshot-read-cached"}
    timings = list(read(folder / "runs.csv"))
    memory = list(read(folder / "memory.csv"))
    for records, cases in [(timings, commands | extras), (memory, commands)]:
        expected = {(pair, side, case) for pair in range(1, env["rounds"] + 1)
                    for side in run.SIDES for case in cases}
        assert len(records) == len(expected)
        for row in records:
            key = row["pair"], row["side"], row["case"]
            expected.remove(key)
            if "samples" not in row:
                continue
            pair, side, case = key
            assert row["order"] == (1 if (pair % 2 == 1) == (side == "baseline") else 2)
            n = row["samples"]
            if case in commands:
                assert row["commands_s"] == round(1e9 * row["commands"] / row["core_ns"])
                assert row["inclusive_s"] == round(1e9 * row["commands"] / row["inclusive_ns"])
                assert row["inclusive_ns"] >= row["core_ns"]
                assert row["fills"] == (n * int(case.split("-")[1]) if case.startswith("sweep-") else 0)
            if raw:
                path = folder / f"{pair:02}-{side}" / f"{case}.ns"
                values = sorted(struct.unpack(f"<{n}Q", path.read_bytes()))
                assert row["p50_ns"] == values[(n - 1) // 2], key
                assert row["p99_ns"] == (values[(99*n - 1) // 100] if n >= 1000 else ""), key
                assert row["max_ns"] == values[-1], key

    with tempfile.TemporaryDirectory() as tmp:
        result = Path(tmp) / "summary.csv"
        run.write_csv(result, run.summarize(timings, memory))
        assert result.read_bytes() == (folder / "summary.csv").read_bytes(), "summary changed"
    print(f"PASS  {len(timings)} timings and {len(memory)} allocation rows")
    if raw:
        print(f"PASS  {sum(t['samples'] for t in timings):,} raw latency samples")


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) > 2:
        raise SystemExit("usage: python3 bench/verify.py [LOCAL_RUN_DIRECTORY]")
    local = len(sys.argv) == 2
    check(Path(sys.argv[1]) if local else run.HERE / "results", local)
