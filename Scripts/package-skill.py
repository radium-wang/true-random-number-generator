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


def package(path, include_host):
    if trng.ROOT != ROOT:
        raise ValueError("Package from the source repository.")
    files = {}
    for rel in ("SKILL.md", "agents/openai.yaml", "references/requests.md", "scripts/trng.py"):
        files[rel] = SKILL / rel
    for rel in trng.sources():
        files["assets/engine/" + rel] = ROOT / rel
    extra = {}
    if include_host:
        if not trng.ready():
            trng.build()
        if not trng.ready():
            raise ValueError("Could not verify the local CLI package.")
        for name in [*trng.FILES, "build.sha256"]:
            item = trng.CACHE / name
            files["assets/engine/" + item.relative_to(ROOT).as_posix()] = item
        for name, body in notices(False):
            extra["assets/notices/" + name] = body
    for item in files.values():
        if not item.is_file() or item.is_symlink() or not item.resolve().is_relative_to(ROOT):
            raise ValueError(f"Invalid package input {item.name}")
    with zipfile.ZipFile(path, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for rel, item in sorted(files.items()):
            z.write(item, NAME + "/" + rel)
        for rel, body in sorted(extra.items()):
            z.writestr(NAME + "/" + rel, body)
    with zipfile.ZipFile(path) as z:
        if z.testzip() is not None:
            raise ValueError("ZIP validation failed.")
    print(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--with-host", action="store_true",
                        help="include a verified local-only executable for this host")
    args = parser.parse_args()
    package(args.destination, args.with_host)
