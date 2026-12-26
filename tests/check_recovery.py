"""Exercise the file format and inject two restore bugs in disposable Rust builds."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/requeue-v1.fb"
EXPECTED = [
    "restored #4  30(8)@2 -> 40(4)@4",
    "retry    #5  original=4 replayed=true new_amendment=false",
    "fill     #6  maker=30 price=100 lots=1",
]


def build(root, target):
    subprocess.run(["cargo", "build", "--example", "recovery", "--offline", "--locked", "-q"],
                   cwd=root, env={**os.environ, "CARGO_TARGET_DIR": str(target)},
                   check=True, timeout=120)
    return target / "debug/examples" / ("recovery.exe" if os.name == "nt" else "recovery")


def resume(binary, path):
    return subprocess.check_output([binary, "resume", path], text=True, timeout=10).splitlines()


def seal(body):
    data = body.encode("ascii")
    return data + f"CRC {zlib.crc32(data):08x}\n".encode("ascii")


def check_files(binary, folder):
    path = folder / "cut4.fb"
    subprocess.run([binary, "save", path], check=True, timeout=10)
    data = path.read_bytes()
    assert data == FIXTURE.read_bytes()
    body = data.decode("ascii").split("CRC ")[0]
    assert seal(body) == data
    assert resume(binary, path) == EXPECTED
    assert subprocess.run([binary, "save", path], capture_output=True, timeout=10).returncode != 0
    assert path.read_bytes() == data

    # Recompute the checksum so these must pass framing and fail deeper checks.
    edits = [
        ("FB 1 1", "FB 3 1", "UnsupportedVersion"),
        ("FB 1 1", "FB 2 1", "RuleMismatch"),
        ("C 1 1 new", "C 1 1 ioc", "InvalidFormat"),
        ("FB 1 1", "FB 1 2", "RuleMismatch"),
        ("7 requeue", "8 requeue", "SessionMismatch"),
        ("7 requeue", "7 keep", "PolicyMismatch"),
        ("4 40 4\n", "3 40 4\n", "InvalidHistory"),
        ("C 2 2", "C 2 1", "InvalidHistory"),
        ("C 2 2", "C 1 2", "InvalidHistory"),
        ("C 4 4 amend 40 4\n", "", "InvalidHistory"),
        ("C 4 4 amend 40 4", "C 4 4 amend 40 9223372036854775808", "InvalidFormat"),
        ("Q S 100 30 8\nQ S 100 40 4", "Q S 100 40 4\nQ S 100 30 8", "InconsistentState"),
        ("Q S 100 40 4", "Q S 100 30 4", "InconsistentState"),
        ("O 40 S 100 10 1 4 4", "O 40 S 100 10 1 1 1", "InconsistentState"),
        ("0 2 4 0 4\n", "0 2 3 0 4\n", "InconsistentState"),
        ("T 40 20", "T 30 20", "InconsistentState"),
        ("R 4 accepted 4 0 0\n", "", "InconsistentState"),
        ("4 4 reduced", "4 4 kept", "InconsistentState"),
    ]
    broken = folder / "bad.fb"
    for before, after, error in edits:
        assert body.count(before) == 1, before
        broken.write_bytes(seal(body.replace(before, after)))
        result = subprocess.run([binary, "resume", broken], capture_output=True,
                                text=True, timeout=10)
        assert result.returncode == 1 and error in result.stderr and not result.stdout, (
            before, result.stderr, result.stdout)
    print(f"PASS  portable fixture, separate processes and {len(edits)} rechecksummed edits")


def fault(folder, label, mutation, expected):
    # Simulate a regression just after the loader's validation. The shipped
    # library has no fault flags, and the original checkout stays untouched.
    work = folder / label
    work.mkdir()
    for file in ("Cargo.toml", "Cargo.lock"):
        shutil.copyfile(ROOT / file, work / file)
    for tree in ("src", "docs", "examples"):
        shutil.copytree(ROOT / tree, work / tree)
    path = work / "src/session/snapshot.rs"
    text = path.read_text(encoding="utf-8")
    anchor = "Ok(candidate)"
    assert text.count(anchor) == 1
    path.write_text(text.replace(anchor, mutation + "\n        " + anchor), encoding="utf-8")
    actual = resume(build(work, work / "target"), FIXTURE)
    assert actual == expected and actual != EXPECTED, (label, actual)
    for want, got in zip(EXPECTED, actual):
        if want != got:
            print(f"CAUGHT  {label}  expected {want}  got {got}")


def main():
    with tempfile.TemporaryDirectory(prefix="ferrumbook-snapshot-") as tmp:
        folder = Path(tmp)
        check_files(build(ROOT, folder / "target"), folder)
        fault(folder, "creation-order",
              "let orders = &candidate.orders;\n"
              "for queue in candidate.book.asks.values_mut() {\n"
              "    queue.make_contiguous().sort_by_key(|o| orders[&o.id].created_seq);\n}",
              ["restored #4  40(4)@4 -> 30(8)@2", EXPECTED[1],
               "fill     #6  maker=40 price=100 lots=1"])
        fault(folder, "lost-receipt", "candidate.history.remove(&4);",
              [EXPECTED[0], "retry    #5  original=5 replayed=false new_amendment=false", EXPECTED[2]])


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run with assertions enabled")
    main()
