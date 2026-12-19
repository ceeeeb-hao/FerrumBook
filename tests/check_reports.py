"""Check the public JSON against hand-calculated cases with Python's standard library."""

import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target" / "debug" / ("ferrumbook.exe" if os.name == "nt" else "ferrumbook")


def verify(case):
    args = [BINARY, ROOT / "docs" / case["file"], "--max-lots", str(case["cap"])]
    report = json.loads(subprocess.check_output([*args, "--format", "json"]))
    probe = report["probe"]
    observed = {
        "file": case["file"],
        "cap": int(probe["cap"]),
        "queue": report["firstQueue"],
        "trade": report["firstTrade"],
        "lots": probe["lots"],
        "verdict": probe["verdict"],
    }
    for key in ("a", "b"):
        observed[key] = [[trade["maker"], trade["lots"]] for trade in probe[key]]
    if observed != case or report["verdict"] != "policy_difference":
        raise ValueError(f"expected {case}, got {observed} ({report['verdict']})")
    print(case["file"], case["cap"], probe["verdict"])


if __name__ == "__main__":
    for expected in json.loads((ROOT / "docs" / "review.expected.json").read_text(encoding="utf8")):
        verify(expected)
