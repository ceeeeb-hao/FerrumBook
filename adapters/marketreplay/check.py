"""Linux acceptance against MarketReplay. Keep the evidence in a fresh directory."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ADAPTER = HERE.relative_to(ROOT)
BINARY = "ferrumbook-marketreplay"
PIN = "60d336b28f6573696f26f19cbb2d4ab4ea210d62"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def build(root, target):
    subprocess.run(["cargo", "build", "--manifest-path", root / ADAPTER / "Cargo.toml",
                    "--release", "--locked", "--offline", "--target-dir", target],
                   cwd=root, check=True)
    return target / "release" / BINARY


def faulty_peer(work):
    # Reuse the Rust-only test's source edit. No runtime fault switch in the peer.
    for folder in (Path("."), ADAPTER):
        for name in ("Cargo.toml", "Cargo.lock"):
            (work / folder).mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / folder / name, work / folder / name)
        shutil.copytree(ROOT / folder / "src", work / folder / "src")
    (work / "docs").mkdir()
    shutil.copyfile(ROOT / "docs/session.md", work / "docs/session.md")
    label, file, old, new, field, seq = runpy.run_path(
        str(ROOT / "tests/check_mutants.py"))["CASES"][0]
    assert field == "field=queue Sell price=100" and seq == 3, label
    path = work / "src" / file
    source = path.read_text()
    assert source.count(old) == 1, "update the partial-fill mutation"
    path.write_text(source.replace(old, new))
    return build(work, work / "target")


def save(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path, help="MarketReplay checkout")
    parser.add_argument("--cli", required=True, type=Path, help="built MarketReplay executable")
    parser.add_argument("--out", required=True, type=Path, help="new evidence directory")
    parser.add_argument("--archive-revision", help="declared commit for a git archive without .git")
    args = parser.parse_args()
    source, mr, out = (p.resolve() for p in (args.source, args.cli, args.out))
    out.mkdir(parents=True)
    peer = build(ROOT, HERE / "target")

    def run(name, *args, rc=0):
        # Preserve the failing command and raw streams even on an unexpected result.
        command = list(map(str, args))
        save(out / (name + ".argv.json"), command)
        result = subprocess.run(command, capture_output=True, timeout=180)
        (out / (name + ".stdout")).write_bytes(result.stdout)
        (out / (name + ".stderr")).write_bytes(result.stderr)
        assert result.returncode == rc, (name, result.returncode, result.stderr[-800:],
                                         result.stdout[-500:])
        return result.stdout

    revision = args.archive_revision
    if (source / ".git").exists():
        revision = run("source", "git", "-C", source, "rev-parse", "HEAD").decode().strip()
    assert revision == PIN, "use the documented MarketReplay revision"
    version = json.loads(run("version", mr, "--version", "--json"))
    assert (version["adapter_protocol"], version["rules"], version["format"]) == ("1", "0.2.0", "1")
    metadata = {
        "marketreplay": revision, "source_kind": "git" if (source / ".git").exists() else "archive",
        "driver": version, "driver_sha256": digest(mr), "peer_sha256": digest(peer),
        "ferrumbook": run("revision", "git", "-C", ROOT, "rev-parse", "HEAD").decode().strip(),
        "working_changes": run("status", "git", "-C", ROOT, "status", "--porcelain").decode(),
        "rustc": run("compiler", "rustc", "--version").decode().strip(),
    }
    save(out / "versions.json", metadata)

    def compare(name, binary, path, mode, size=1, difference=None):
        report = json.loads(run(name, mr, "compare", "--input", path, "--adapter", binary,
                                "--mode", mode, "--batch-size", size, rc=1 if difference else 0))
        assert report["mode"] == mode and report["candidate"] == "external"
        if difference:
            seq, field = difference
            assert report["status"] == "divergence" and report["seq"] == str(seq)
            assert report["difference"] == {"field": field, "expected": "40", "actual": "30"}
        else:
            assert report["status"] == "match"
            assert int(report["commands"]) == len(path.read_bytes().splitlines()) - 1

    examples = source / "examples"
    fifo = out / "fifo.jsonl"
    shutil.copyfile(examples / fifo.name, fifo)
    for mode in ("trades", "full", "aggregate"):
        compare("fifo-" + mode, peer, fifo, mode)
    session = out / "session.jsonl"
    shutil.copyfile(HERE / "cases/session.jsonl", session)
    for mode in ("trades", "full", "aggregate"):
        compare("session-" + mode, peer, session, mode)
    clean_report = run("clean-report", mr, "explain", "--input", session,
                       "--adapter", peer, "--format", "markdown")
    (out / "session.md").write_bytes(clean_report)
    stream = run("receipts", mr, "replay", "--adapter", peer, "--input", session)
    receipts = [row for row in map(json.loads, stream.splitlines()) if row["type"] == "receipt"]
    assert [r["outcome"] for r in receipts] == [
        "invalid_order", "accepted", "duplicate_order", "accepted", "accepted",
        "already_filled", "already_cancelled", "unknown_order", "command_conflict",
        "accepted", "accepted", "invalid_order", "accepted", "unknown_order"]
    assert [r["seq"] for r in receipts if r["replayed"]] == ["10", "11", "12", "14"]
    assert receipts[9]["trades"] == receipts[3]["trades"] and receipts[9]["new_trade_count"] == "0"
    assert receipts[10]["cancelled"] == "6" and receipts[10]["newly_cancelled"] == "0"
    unsupported = out / "amend.jsonl"
    unsupported.write_bytes(fifo.read_bytes().splitlines(keepends=True)[0] +
                            b'{"type":"amend_remaining","seq":"1","time_us":"1",'
                            b'"command_id":"1","order_id":"40","remaining":"1"}\n')
    run("unsupported", mr, "compare", "--adapter", peer, "--input", unsupported, rc=2)

    for scenario in ("fifo", "sweep", "cancel", "retry"):
        path = out / (scenario + "-generated.jsonl")
        run("generate-" + scenario, mr, "generate", "--scenario", scenario,
            "--rounds", 16, "--seed", 42, "--output", path)
        compare(scenario + "-batch", peer, path, "full", size=64)

    # Exercise the driver's own restart, protocol error and observation checks.
    for case in ("equivalence", "handshake", "frames", "restart", "timeout", "explain", "depth"):
        run(case, sys.executable, source / "tests/adapter.py", mr, peer, case)
    print("PASS  FIFO, 64-event batches and seven MarketReplay driver suites", flush=True)

    campaigns = {}
    for profile in ("limit", "retry"):
        hashes = None
        for mode in ("trades", "full"):
            name = profile + "-" + mode
            summary = json.loads(run(name, mr, "fuzz", "--profile", profile, "--seed", 42,
                                     "--scenarios", 32, "--max-events", 64, "--mode", mode,
                                     "--adapter", peer, "--shrink", "--dir", out / name))
            assert summary["status"] == "match" and len(summary["cases"]) == 32
            current = []
            for case in summary["cases"]:
                assert case["violation"] is None
                checksum = digest(out / name / case["input"])
                assert checksum == case["sha256"]
                current.append(checksum)
            assert hashes is None or hashes == current, "modes replayed different inputs"
            hashes = current
            campaigns[name] = summary["events_checked"]
            print("PASS ", name, campaigns[name], "first-pass events", flush=True)

    noisy = out / "noisy.jsonl"
    noisy.write_bytes(run("noise", sys.executable, examples / "noisy_fifo.py"))
    with tempfile.TemporaryDirectory(prefix="fifo-fault-") as tmp:
        bad = faulty_peer(Path(tmp))
        metadata["faulty_peer_sha256"] = digest(bad)
        save(out / "versions.json", metadata)
        report = run("fault-report", mr, "explain", "--input", fifo,
                     "--adapter", bad, "--format", "markdown", rc=1)
        (out / "fifo-fault.md").write_bytes(report)
        compare("fault-aggregate", bad, fifo, "aggregate")
        for mode, seq, field in (("full", 3, "asks[0].order_id"), ("trades", 4, "trades[0].maker")):
            compare("fault-" + mode, bad, fifo, mode, difference=(seq, field))
            folder = out / ("reduced-" + mode)
            reduction = json.loads(run("shrink-" + mode, mr, "shrink", "--input", noisy,
                                       "--adapter", bad, "--mode", mode, "--batch-size", 1,
                                       "--budget-ms", 90000, "--dir", folder))
            assert reduction["status"] == "reproduced" and reduction["original_count"] == 1004
            assert reduction["original_seq"] == [201, 402, 603, 804][:seq]
            reduced = folder / "input.jsonl"
            compare("recheck-" + mode, bad, reduced, mode, difference=(seq, field))
            compare("control-" + mode, peer, reduced, mode)
            print(f"CAUGHT  {mode}  {field}  40 -> 30  (1004 -> {seq} commands)", flush=True)
    save(out / "passed.json", {"events_checked": campaigns, "versions": metadata})


if __name__ == "__main__":
    if not __debug__ or os.environ.get("PYTHONOPTIMIZE"):
        raise SystemExit("run without Python optimization so all assertions are active")
    main()
