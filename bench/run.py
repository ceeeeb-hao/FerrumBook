"""Paired Linux runs with a single harness, pinned core and two local Git commits."""

import argparse
import csv
import hashlib
import io
import json
import math
import os
from pathlib import Path
import platform
import shutil
import statistics
import struct
import subprocess
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
FLAGS = ["--edition=2021", "-Copt-level=3", "-Ccodegen-units=1", "-Cdebuginfo=1", "-Dwarnings"]
SIDES = ["baseline", "candidate"]


def output(*cmd, cwd=ROOT, env=None):
    return subprocess.check_output(cmd, cwd=cwd, env=env, text=True).strip()


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def build(rev, dest):
    dest.mkdir()
    archive = dest / "source.tar"
    subprocess.run(["git", "archive", "-o", archive, rev, "Cargo.toml", "src", "docs"],
                   cwd=ROOT, check=True)
    subprocess.run(["tar", "xf", archive], cwd=dest, check=True)
    (dest / "bench").mkdir()
    for path in HERE.glob("*.rs"):
        shutil.copyfile(path, dest / "bench" / path.name)
    version = tomllib.loads((dest / "Cargo.toml").read_text())["package"]["version"]
    env = dict(os.environ, CARGO_PKG_VERSION=version)
    output("rustc", *FLAGS, "--crate-type=rlib", "--crate-name=ferrumbook_core",
           "src/lib.rs", cwd=dest, env=env)
    for binary, flags in [("timer", []), ("meter", ["--cfg", "meter"])]:
        output("rustc", *FLAGS, *flags, "--extern", "ferrumbook_core=libferrumbook_core.rlib",
               "bench/main.rs", "-o", binary, cwd=dest, env=env)


def rows(data):
    for row in csv.reader(io.StringIO(data)):
        yield row[0], *map(int, row[1:])


def write_csv(path, records):
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(records[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(records)


def describe(path, text, side, pair, order):
    result = []
    for case, n, commands, fills, ns, total in rows(text):
        data = (path / (case + ".ns")).read_bytes()
        values = sorted(struct.unpack(f"<{n}Q", data))
        p50 = values[math.ceil(n * 0.50) - 1]
        result.append(dict(pair=pair, order=order, side=side, case=case, samples=n,
                           commands=commands, fills=fills, core_ns=ns, inclusive_ns=total,
                           commands_s=round(commands * 1e9 / ns) if ns else "",
                           inclusive_s=round(commands * 1e9 / total) if total else "",
                           p50_ns=p50, p99_ns=values[math.ceil(n * .99) - 1] if n >= 1000 else "",
                           max_ns=values[-1], p50_ns_per_fill=p50 * n / fills if fills else ""))
    return result


def summarize(records, memory):
    summary = []
    for case in dict.fromkeys(r["case"] for r in records):
        def series(key, side):
            return [r[key] for r in records if r["case"] == case and r["side"] == side]

        a, b = (series("p50_ns", s) for s in SIDES)
        paired = [100 * (y / x - 1) for x, y in zip(a, b)]
        row = dict(case=case, samples=series("samples", "candidate")[0],
                   p50_change_pct=round(statistics.median(paired), 2),
                   faster_pairs=sum(y < x for x, y in zip(a, b)))
        for side, times in zip(SIDES, (a, b)):
            row[side + "_min_p50"] = min(times)
            row[side + "_max_p50"] = max(times)
            for key in ("p50_ns", "p99_ns", "commands_s", "inclusive_s", "p50_ns_per_fill"):
                values = series(key, side)
                row[side + "_" + key] = statistics.median(values) if values[0] != "" else ""
            row[side + "_worst_ns"] = max(series("max_ns", side))
            for key in ("allocations", "requested_bytes", "retained_bytes"):
                samples = [r[key] / r["commands"] for r in memory
                           if r["case"] == case and r["side"] == side]
                row[side + "_" + key + "_per_cmd"] = round(statistics.median(samples), 3) if samples else ""
        summary.append(row)
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True)
    parser.add_argument("--candidate", default="HEAD")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cpu", required=True, type=int)
    parser.add_argument("--rounds", default=6, type=int)
    parser.add_argument("--cycles", default=10000, type=int)
    parser.add_argument("--seed", default=42, type=int)
    args = parser.parse_args()
    if args.cpu not in os.sched_getaffinity(0) or args.cycles < 1 or args.rounds < 1 or not 0 <= args.seed < 2**64:
        parser.error("choose an available CPU, positive counts and a u64 seed")
    dest = args.out.resolve()
    dest.mkdir(parents=True)
    revisions = {s: output("git", "rev-parse", "--verify", "--end-of-options",
                           getattr(args, s) + "^{commit}") for s in SIDES}
    cpu = Path(f"/sys/devices/system/cpu/cpu{args.cpu}")
    governor = cpu / "cpufreq/scaling_governor"
    info = dict(revisions=revisions, flags=FLAGS, cpu=args.cpu, rounds=args.rounds,
                cycles=args.cycles, seed=args.seed, rustc=output("rustc", "-Vv"),
                kernel=platform.release(), python=platform.python_version(),
                model=next(line.split(":")[-1].strip() for line in Path("/proc/cpuinfo").read_text()
                           .splitlines() if line.startswith("model name")),
                siblings=(cpu / "topology/thread_siblings_list").read_text().strip(),
                governor=governor.read_text().strip() if governor.exists() else "unknown",
                harness={p.name: digest(p) for p in [Path(__file__), *sorted(HERE.glob("*.rs"))]})
    records, memory = [], []
    with tempfile.TemporaryDirectory(prefix="ferrum-measure-") as tmp:
        work = Path(tmp)
        for side in SIDES:
            build(revisions[side], work / side)
        # Children inherit this mask. No machine-wide tuning or privileges.
        os.sched_setaffinity(0, {args.cpu})
        info["filesystem"] = output("stat", "-f", "-c", "%T", work)

        def execute(side, action, folder):
            tool = "meter" if action == "memory" else "timer"
            return output(work / side / tool, action, str(args.cycles), str(args.seed), cwd=folder)

        for side in SIDES:
            check = work / side / "check"
            check.mkdir()
            execute(side, "check", check)
            hashes = {p.stem: digest(p) for p in sorted(check.glob("*.fb"))}
            if not hashes or hashes != info.setdefault("checkpoints", hashes):
                raise RuntimeError("preflight snapshots differ")
            shutil.rmtree(check)
        (dest / "environment.json").write_text(json.dumps(info, indent=2) + "\n")
        print(f"Preflight matched {len(hashes)} checkpoints", flush=True)
        for pair in range(1, args.rounds + 1):
            for order, side in enumerate(SIDES if pair % 2 else reversed(SIDES), 1):
                label = f"{pair:02}-{side}"
                temp = work / label
                temp.mkdir()
                data = execute(side, "time", temp)
                results = describe(temp, data, side, pair, order)
                if not hashes.keys() <= {r["case"] for r in results}:
                    raise RuntimeError("incomplete timing run")
                records.extend(results)
                for case, n, calls, size, live in rows(execute(side, "memory", temp)):
                    memory.append(dict(pair=pair, side=side, case=case, commands=n,
                                       allocations=calls, requested_bytes=size, retained_bytes=live))
                shutil.copytree(temp, dest / label)
                print(label, "complete", flush=True)
        write_csv(dest / "runs.csv", records)
        write_csv(dest / "memory.csv", memory)
        write_csv(dest / "summary.csv", summarize(records, memory))


if __name__ == "__main__":
    main()
