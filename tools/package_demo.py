"""Build or verify the two self-contained reports linked from the homepages."""
import argparse
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "docs/ferrumbook-demo.zip"


def reports(market_replay, folder):
    cargo = ["cargo", "run", "--quiet", "--locked", "--offline"]
    queue = folder / "queue.html"
    cases = folder / "cases"
    review = folder / "review"
    subprocess.run([*cargo, "--", "--format", "html", "--out", queue], cwd=ROOT, check=True)
    subprocess.run([*cargo, "--example", "order_events", "--", cases], cwd=ROOT, check=True)
    subprocess.run([market_replay, "race", "report", "--case", cases / "B",
                    "--compare", cases / "C", "--dir", review], cwd=ROOT, check=True)
    return {"queue.html": queue.read_bytes(), "ioc.html": (review / "report.html").read_bytes(),
            "LICENSE.txt": (ROOT / "LICENSE").read_bytes()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True, help="MarketReplay executable")
    parser.add_argument("--check", action="store_true", help="compare contents without writing")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="ferrumbook-demo-") as tmp:
        files = reports(args.cli.resolve(), Path(tmp))
    if args.check:
        # Compare uncompressed bytes so that zlib versions can differ.
        with ZipFile(ARCHIVE) as archive:
            if archive.namelist() != list(files):
                raise SystemExit("unexpected demo archive entries")
            for name, data in files.items():
                if archive.read(name) != data:
                    raise SystemExit(f"stale demo file: {name}")
        print("PASS  queue and IOC reports match the download")
        return

    with ZipFile(ARCHIVE, "w") as archive:
        for name, data in files.items():
            entry = ZipInfo(name)  # fixed timestamp, no local paths
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            archive.writestr(entry, data, compress_type=ZIP_DEFLATED, compresslevel=9)


if __name__ == "__main__":
    main()
