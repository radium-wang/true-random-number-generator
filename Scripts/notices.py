#!/usr/bin/env python3
"""Collect dependency notices for local redistribution of compiled binaries."""
import argparse
import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def command(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def notices(remote, targets=None):
    host = next(line[6:] for line in command("rustc", "-vV").splitlines()
                if line.startswith("host: "))
    flags = [] if remote else ["--no-default-features"]
    targets = targets or [host]
    packages = {}
    for target in sorted(set(targets)):
        data = json.loads(command("cargo", "metadata", "--format-version", "1", "--locked",
                                  "--filter-platform", target, *flags))
        for pkg in data["packages"]:
            packages[pkg["id"]] = pkg
    files = {}
    parts = ["Third-party software notices", "Rust targets " + ", ".join(sorted(set(targets))), ""]
    for pkg in sorted(packages.values(), key=lambda p: (p["name"], p["version"])):
        if not pkg["source"]:
            continue
        label = f'{pkg["name"]} {pkg["version"]}'
        parts.append(f'{label}     {pkg["license"] or "See license file"}')
        base = Path(pkg["manifest_path"]).parent
        for path in sorted(base.iterdir()):
            if path.name.lower().startswith(("license", "copying", "notice", "copyright")) and path.is_file():
                content = path.read_text(encoding="utf-8", errors="replace").strip()
                files.setdefault(content, []).append(f"{label} / {path.name}")
    for body, names in files.items():
        parts.extend(("", "=" * 68, *names, "", body))
    yield "ThirdPartyNotices.txt", ("\n".join(parts) + "\n").encode()
    library = Path(command("rustc", "--print", "sysroot")) / "share/doc/rust/COPYRIGHT-library.html"
    if library.is_file():
        yield "RustLibraryNotices.html", library.read_bytes()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--remote", action="store_true")
    parser.add_argument("--target", action="append")
    args = parser.parse_args()
    for name, data in notices(args.remote, args.target):
        with (args.directory / name).open("xb") as f:
            f.write(data)
