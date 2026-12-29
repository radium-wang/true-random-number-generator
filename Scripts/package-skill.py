#!/usr/bin/env python3
"""Create a portable Codex Skill from an explicit list of source files."""
import argparse
import sys
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[1]
NAME = "true-random-number-generator"
SKILL = ROOT / ".agents" / "skills" / NAME
sys.path.insert(0, str(SKILL / "scripts"))
import trng
from notices import notices

TARGETS = {
    "darwin-arm64": "aarch64-apple-darwin",
    "darwin-x86_64": "x86_64-apple-darwin",
    "linux-x86_64": "x86_64-unknown-linux-musl",
    "win32-amd64": "x86_64-pc-windows-gnu",
}


def include_runtime(folder, files, stamp):
    """Include a trusted CLI build, rejecting stale source and mismatched files."""
    platform = folder.name
    if platform not in TARGETS or folder.is_symlink():
        raise ValueError(f"Unsupported build directory {platform}")
    names = ["trng.exe" if platform.startswith("win32") else "trng"]
    if platform.startswith("darwin"):
        names.append("trng-sensor")
    marker = folder / "build.sha256"
    if marker.is_symlink() or not marker.is_file():
        raise ValueError(f"Missing build receipt for {platform}")
    if marker.read_text(encoding="ascii") != trng.manifest(folder, stamp, names):
        raise ValueError(f"Source or executable checksum mismatch for {platform}")
    for filename in [*names, marker.name]:
        rel = f"assets/engine/dist/cli/{platform}/{filename}"
        if rel in files:
            raise ValueError(f"Duplicate runtime for {platform}")
        files[rel] = folder / filename
    return TARGETS[platform]


def package(path, include_host, runtimes):
    if trng.ROOT != ROOT:
        raise ValueError("Package from the source repository.")
    files = {}
    for rel in ("SKILL.md", "agents/openai.yaml", "references/requests.md", "scripts/trng.py"):
        files[rel] = SKILL / rel
    for rel in trng.sources():
        files["assets/engine/" + rel] = ROOT / rel
    for item in files.values():
        if not item.is_file() or item.is_symlink() or not item.resolve().is_relative_to(ROOT):
            raise ValueError(f"Invalid source file {item.name}")
    if include_host:
        if not trng.ready():
            trng.build()
        if not trng.ready():
            raise ValueError("Could not verify the local CLI package.")
        runtimes = [trng.CACHE, *runtimes]
    stamp = trng.stamp()
    targets = [include_runtime(d, files, stamp) for d in runtimes]
    extra = dict(notices(False, targets)) if targets else {}
    with zipfile.ZipFile(path, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for rel, item in sorted(files.items()):
            z.write(item, NAME + "/" + rel)
        for rel, body in sorted(extra.items()):
            z.writestr(NAME + "/assets/notices/" + rel, body)
    with zipfile.ZipFile(path) as z:
        if z.testzip() is not None:
            raise ValueError("ZIP validation failed.")
    print(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--with-host", action="store_true",
                        help="include a local-only executable for this host")
    parser.add_argument("--add-runtime", type=Path, action="append", default=[],
                        help="also include a trusted dist/cli/<platform> build from the same source")
    args = parser.parse_args()
    package(args.destination, args.with_host, args.add_runtime)
