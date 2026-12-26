"""Independent checks for the Rust example and a MarketReplay race CLI checkout."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PASS = "no_violation_in_scope"
POLICIES = ("eager", "guarded", "cautious")
FILES = ("case.json", "events.jsonl", "schedule.jsonl")
# Hand-calculated facts. No output of the matching library is used as an oracle.
PARTIAL = ([("2-0", "4")], "4", "6")
CASES = {
    "A": PARTIAL, "B": PARTIAL, "C": PARTIAL, "duplicate": PARTIAL,
    "lost": PARTIAL, "reconnect": PARTIAL,
    "split": ([("3-0", "1"), ("3-1", "3")], "4", "6"),
    "empty": ([], "0", "10"),
    "full": ([("2-0", "10")], "10", "0"),
}


def revision(repo):
    def git(*args):
        return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()
    return {"commit": git("rev-parse", "HEAD"), "dirty": bool(git("status", "--porcelain"))}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def check(report, name, policy, oracle):
    rows = report["timeline"]
    actions = [(row["choice"]["at"], a) for row in rows for a in row["actions"]]
    terminal = [(at, a["wait"]) for at, a in actions if a["kind"] == "terminal"]
    intents = [a["qty"] for _, a in actions if a["kind"] == "intent"]
    fills = [a["trade_id"] for _, a in actions if a["kind"] == "trade"]
    trades, qty, residual = CASES[name]
    assert fills == ([] if name == "lost" else [key for key, _ in trades])
    assert report["final"]["known"] == ("0" if name == "lost" else qty)
    late = name in ("B", "C", "lost", "reconnect")
    held = late and policy == "guarded"
    blocked = late and policy == "cautious"
    timeout = held and name == "lost"
    expected = {"Q1": PASS, "Q2": PASS, "Q3": PASS, "Q4": PASS}
    if timeout:
        expected["Q3"] = "inconclusive"
        assert ("8", "reconcile") in [(at, a["kind"]) for at, a in actions]
    elif late and not held:
        expected["Q3"] = "violation"
        assert report["first_violation"]["at"] == "4"
        if not blocked:
            expected["Q4"] = "violation"
            assert report["violations"][-1]["excess"] == "4"
    assert report["checks"] == expected, (name, policy, report)
    assert terminal == ([] if timeout else [("7", "3") if held else ("4", "0")])
    intended = "0" if timeout or blocked else "10" if late and not held else residual
    assert intents == ([] if intended == "0" else [intended])
    assert report["final"]["intended"] == intended
    assert report["final"]["reconciling"] == (timeout or blocked)
    if name in ("A", "B", "C"):
        # Reuse MarketReplay's frozen step-02 arithmetic without copying its inputs.
        ref = json.loads((oracle / name / "expected.json").read_text(encoding="utf8"))
        timing, = [row["timing"] for row in rows if "timing" in row]
        assert (timing["pattern"], timing["queue_ms"]) == (ref["timing"], ref["queue_ms"])
        if policy != "cautious":
            assert ref[policy]["intent"] == intended
            assert ref[policy]["issues"] == [v["check"] for v in report["violations"]]
    return "inconclusive" if timeout else "violation" if late and not held else PASS


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True, help="MarketReplay source checkout")
    parser.add_argument("--cli", type=Path, required=True, help="MarketReplay binary")
    parser.add_argument("--out", type=Path, required=True, help="new evidence directory")
    args = parser.parse_args()
    out, cli, src = args.out.resolve(), args.cli.resolve(), args.source.resolve()
    out.mkdir(parents=True)
    cases = out / "inputs"
    subprocess.run(["cargo", "run", "--locked", "--offline", "--example", "order_events",
                    "--", cases], cwd=ROOT, check=True, timeout=180)
    assert set(p.name for p in cases.iterdir()) == set(CASES)
    results = {}
    for name, (trades, qty, residual) in CASES.items():
        directory = cases / name
        assert set(p.name for p in directory.iterdir()) == set(FILES)
        manifest = json.loads((directory / FILES[0]).read_text(encoding="utf8"))
        assert manifest["mode"] == "synthetic"
        assert manifest["facts"] == dict(requested="10", cumulative=qty, canceled=residual,
                                         active="0", fills=[dict(trade_id=k, qty=q) for k, q in trades])
        events = [json.loads(line) for line in (directory / FILES[1]).read_text().splitlines()]
        if name in ("duplicate", "reconnect"):
            assert [e["trade_id"] for e in events if e["kind"] == "trade"] == ["2-0", "2-0"]
            assert sum(e["kind"] == "terminal" for e in events) == 2
        entry = {"sha256": {f: sha((directory / f).read_bytes()) for f in FILES}}
        for policy in POLICIES:
            process = subprocess.run([cli, "race", "replay", "--case", directory,
                                      "--consumer", policy + "/1"], capture_output=True, timeout=15)
            (out / f"{name}-{policy}.json").write_bytes(process.stdout)
            assert process.returncode in (0, 1), (name, policy, process.returncode, process.stderr)
            report = json.loads(process.stdout)
            verdict = check(report, name, policy, src / "tests/race/fixtures")
            assert report["observation"] == verdict and process.returncode == int(verdict != PASS)
            entry[policy] = verdict
        results[name] = entry
    summary = {"ferrumbook": revision(ROOT), "marketreplay": revision(src),
               "cli_sha256": sha(cli.read_bytes()), "cases": results}
    (out / "passed.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf8")
    print(f"PASS {len(results)} synthetic IOC cases x {len(POLICIES)} policies")


if __name__ == "__main__":
    if not __debug__ or sys.flags.optimize:
        raise SystemExit("assertions required")
    main()
