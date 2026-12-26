"""Exercise the documented entry points from committed sources with no Cargo cache."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]


def check_docs(root):
    for path in root.rglob("*.md"):
        for url in re.findall(r"\]\(([^)]+)\)", path.read_text(encoding="utf8")):
            if not url.startswith(("https://", "http://", "#")):
                assert (path.parent / url.split("#")[0]).is_file(), (path, url)
    pages = [(root / name).read_text(encoding="utf8") for name in ("README.md", "README.zh-CN.md")]
    blocks = [re.findall(r"```(\w+)\n(.*?)```", page, re.S) for page in pages]
    assert blocks[0] == blocks[1], "README examples differ by language"
    return blocks[0]


def check_packets(root, run):
    out = root / "target/trial"
    run(sys.executable, "tools/trial.py", out)
    for group in ("X", "Y"):
        notes = {}
        for reader in ("1", "2"):
            raw = (reader, group) in (("1", "X"), ("2", "Y"))
            mode = "orders.csv" if raw else "review.html"
            with ZipFile(out / f"reader-{reader}-{group}.zip") as kit:
                expected = {"START.txt", "answers.csv"}
                for i in range(1, 4):
                    note = f"{group}{i}/observation.txt"
                    expected.update([note, f"{group}{i}/{mode}"])
                    assert kit.read(note) == notes.setdefault(note, kit.read(note))
                assert set(kit.namelist()) == expected and kit.testzip() is None


def check(root, env):
    def run(*argv, cwd=root, code=0):
        result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=180)
        assert result.returncode == code, (argv, result.returncode, result.stderr.decode(errors="replace"))
        return result.stdout.decode("utf8").replace("\r\n", "\n")

    blocks = check_docs(root)
    # Do not forward arbitrary shell commands from Markdown.
    cargo = ["cargo", "run", "--quiet", "--locked", "--offline"]
    review = [*cargo, "--", "--format", "html", "--out", "review.html"]
    events = [*cargo, "--example", "order_events", "--", "target/ioc"]
    example = [*cargo, "--example", "priority"]
    recovery = [*cargo, "--example", "recovery", "--"]
    path = "target/after-four.fb"
    save, resume = [*recovery, "save", path], [*recovery, "resume", path]
    commands = [line for lang, body in blocks if lang == "sh" for line in body.splitlines()]
    version = re.search(r'^version = "([^"]+)"', (root / "Cargo.toml").read_text(), re.M)[1]
    checkout = ["git clone --depth 1 https://github.com/ceeeeb-hao/FerrumBook.git",
                "cd FerrumBook"]
    assert commands == checkout + [" ".join(cmd) for cmd in (review, events, example, save, resume)]
    run(*review)
    output = root / "review.html"
    html = output.read_text(encoding="utf8")
    with ZipFile(root / "docs/ferrumbook-demo.zip") as demo:
        assert demo.namelist() == ["queue.html", "ioc.html", "LICENSE.txt"]
        assert demo.read("queue.html") == output.read_bytes()
        assert demo.read("LICENSE.txt") == (root / "LICENSE").read_bytes()
        assert demo.testzip() is None

    run(*events)
    cases = root / "target/ioc"
    assert {p.name for p in cases.iterdir()} == {
        "A", "B", "C", "duplicate", "lost", "reconnect", "split", "empty", "full",
    }
    for name in "ABC":
        case = json.loads((cases / name / "case.json").read_text(encoding="utf8"))
        assert case["facts"] == dict(requested="10", cumulative="4", canceled="6", active="0",
                                     fills=[dict(trade_id="2-0", qty="4")])
    print("PASS  offline archive, nine IOC scenarios and shared A/B/C facts")
    run(*review, code=2)
    assert output.read_text(encoding="utf8") == html
    report = run(*cargo, "--", "--format", "json").strip()
    assert report in html and "__REPORT__" not in html
    data = json.loads(report)
    assert data["engine"] == version
    assert (data["schema"], data["rules"], data["firstQueue"], data["firstTrade"]) == (1, 1, 4, 6)
    assert [data["frames"][-1][k]["newTrades"][0]["maker"] for k in "ab"] == ["40", "30"]
    assert [data["probe"][k][0]["maker"] for k in "ab"] == ["40", "30"]
    assert data["probe"]["lots"] == "1"
    deep = json.loads(run(*cargo, "--", "docs/deep.csv", "--max-lots", "5", "--format", "json"))
    assert deep["firstTrade"] is None and deep["probe"]["verdict"] == "no_difference_within_bound"
    assert run(*cargo, "--", "--no-trace").count("processed 6 inputs") == 2
    assert "maker 40" in run(*example).splitlines()[-1].split("|")[0]
    saved = run(*save)
    run(*save, code=1)
    assert (root / path).read_bytes() == (root / "tests/fixtures/requeue-v1.fb").read_bytes()
    assert saved + run(*resume) == dict(blocks)["text"]
    print("PASS  local docs, bilingual commands, policy review, capped probe and restart")

    app = root.parent / "consumer"
    (app / "src").mkdir(parents=True)
    package = '[package]\nname = "consumer"\nversion = "0.1.0"\nedition = "2021"\n'
    (app / "Cargo.toml").write_text(package + dict(blocks)["toml"], encoding="utf8")
    (app / "src/main.rs").write_text(dict(blocks)["rust"], encoding="utf8")
    run("cargo", "run", "--offline", cwd=app)
    check_packets(root, run)
    print("PASS  external Rust consumer and four crossover packets")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run with assertions enabled")
    with TemporaryDirectory(prefix="ferrumbook-preview-") as tmp:
        base = Path(tmp)
        checkout = base / "FerrumBook"
        archive = base / "source.zip"
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
        print("Testing committed revision", revision, flush=True)
        subprocess.run(["git", "archive", "--format=zip", "-o", archive, revision], cwd=ROOT, check=True)
        with ZipFile(archive) as source:
            source.extractall(checkout)
        check(checkout, dict(os.environ, CARGO_HOME=str(base / "cargo"),
                             CARGO_TARGET_DIR=str(checkout / "target"), CARGO_NET_OFFLINE="true"))
