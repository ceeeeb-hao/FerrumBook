"""Run the same differential test on clean and deliberately faulty temporary copies."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TEST = "six_and_late_retries"
CASES = [
    (
        "partial fill sends maker to tail",
        "lib.rs",
        "queue.pop_front();\n                }",
        "queue.pop_front();\n                } else { queue.rotate_left(1); }",
        "field=queue Sell price=100",
        3,
    ),
    (
        "retry publishes historical fills again",
        "session.rs",
        "if self.replayed {\n            &[]",
        "if self.replayed {\n            &self.result.trades",
        "field=new_trades",
        8,
    ),
    (
        "amendment interprets remaining as total",
        "session.rs",
        "let previous_remaining = order.remaining();",
        "let remaining = remaining - order.filled as i64;\n"
        "        let previous_remaining = order.remaining();",
        "field=remaining",
        4,
    ),
]


def run(case=None):
    with tempfile.TemporaryDirectory(prefix="ferrumbook-check-") as tmp:
        work = Path(tmp)
        for file in ("Cargo.toml", "Cargo.lock"):
            shutil.copyfile(ROOT / file, work / file)
        for folder in ("src", "docs", "tests/verification"):
            shutil.copytree(ROOT / folder, work / folder)

        if case:
            label, file, original, mutation, field, seq = case
            path = work / "src" / file
            source = path.read_text(encoding="utf-8")
            if source.count(original) != 1:
                raise RuntimeError(f"{label}: expected exactly one mutation site")
            path.write_text(source.replace(original, mutation), encoding="utf-8")

        # A new target directory per build prevents artifact reuse across faults.
        result = subprocess.run(
            ["cargo", "test", "--locked", "--offline", "--test", "verification",
             TEST, "--", "--exact", "--nocapture"],
            cwd=work,
            env={**os.environ, "CARGO_TARGET_DIR": str(work / "target"), "CARGO_TERM_COLOR": "never"},
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            encoding="utf-8",
            errors="replace",
            timeout=120,
        )
        log = result.stdout
        if not case:
            if result.returncode or "1 passed; 0 failed" not in log:
                raise RuntimeError(f"clean control failed\n{log}")
            print("PASS  clean control")
            return

        marker = f"{field} six ReduceKeeps seq={seq}\n"
        if result.returncode != 101 or marker not in log or "0 passed; 1 failed" not in log:
            raise RuntimeError(f"{label}: missing expected test failure {marker}{log}")
        # Independently pin the counterexample to the review scenario. Its
        # two additional deliveries retry the amendment and the earlier fill.
        rows = (ROOT / "docs/priority.csv").read_text(encoding="utf-8").splitlines()
        rows.extend(["7,4,amend_remaining,40,,,,4", "8,3,new,20,buy,100,4,"])
        actual = log.split(marker, 1)[1].splitlines()[:seq + 1]
        if actual != rows[:seq + 1]:
            raise RuntimeError(f"{label}: incorrect failure prefix {actual}")
        print(f"CAUGHT  {label}  input {seq}  {field}")


if __name__ == "__main__":
    run()
    for fault in CASES:
        run(fault)
