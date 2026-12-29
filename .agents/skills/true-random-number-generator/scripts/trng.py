#!/usr/bin/env python3
"""Build or run the local-only Rust sampler. The desktop app is never needed."""
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SKILL = Path(__file__).resolve().parents[1]
PACKED = SKILL / "assets" / "engine"
ROOT = PACKED if PACKED.is_dir() else SKILL.parents[2]
MAC = sys.platform == "darwin"
HOST = f"{sys.platform}-{platform.machine().lower()}"
BINARY = "trng.exe" if os.name == "nt" else "trng"
FILES = [BINARY] + (["trng-sensor"] if MAC else [])
CACHE = ROOT / "dist" / "cli" / HOST
LIMIT = 32 * 1024 * 1024
HELP = """Run the hardware sampler locally. This build excludes the network client.

  trng.py sources                Report build features without starting capture
  trng.py check | plan           Preview a basic request or a research task
  trng.py draw DIR [file]        Sample once, verify, save batch.json and values.csv
  trng.py verify [file]          Verify an existing batch without sampling
  trng.py export [file]          Verify and convert an existing batch to CSV
  trng.py --build                Rebuild the local CLI from source

All other commands and arguments pass through to trng. Use 'trng.py help'
for the full command list. Pipe JSON to stdin or give a file path.
A source build may need to fetch locked Rust dependencies once. Set
CARGO_NET_OFFLINE=true to fail instead of fetching missing dependencies."""


def sources():
    """Files required for a standalone build, relative to the project root."""
    paths = [
        "Cargo.toml", "Cargo.lock", "src/study/catalog.json",
        "macOS/SensorMain.swift", "macOS/Sensors.swift", "Resources/SensorInfo.plist",
    ]
    paths.extend(p.relative_to(ROOT).as_posix() for p in (ROOT / "src").rglob("*.rs"))
    return sorted(paths)


def sha(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Expected a regular file at {path}")
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stamp():
    h = hashlib.sha256()
    h.update(sha(Path(__file__)).encode())
    for name in sources():
        h.update((name + "\n" + sha(ROOT / name) + "\n").encode())
    return h.hexdigest()


def manifest(directory, input_hash, names=FILES):
    lines = [input_hash + "  sources"]
    lines += [sha(directory / name) + "  " + name for name in names]
    return "\n".join(lines) + "\n"


def ready():
    marker = CACHE / "build.sha256"
    if not marker.is_file() or marker.is_symlink():
        return False
    expected = marker.read_text(encoding="ascii")
    h = stamp()
    if not expected.startswith(h + "  sources\n"):
        return False
    if expected != manifest(CACHE, h):
        raise ValueError("Local CLI checksum mismatch. Inspect the package or run --build from trusted source.")
    if not all(os.access(CACHE / name, os.X_OK) for name in FILES):
        raise ValueError("The CLI is not executable. Extract the ZIP with permissions intact or run --build.")
    return True


def build():
    if not (ROOT / "Cargo.toml").is_file():
        raise ValueError("Missing engine source. Use the full repository or the complete portable skill ZIP.")
    if not shutil.which("cargo") or not shutil.which("rustc"):
        raise ValueError("Install Rust 1.90+ with Cargo, or use the portable skill for this platform.")
    if MAC and not shutil.which("xcrun"):
        raise ValueError("Install the Xcode command line tools to build the Mac sensor helper.")
    env = os.environ.copy()
    if MAC:
        env["MACOSX_DEPLOYMENT_TARGET"] = "14.0"
    if env.get("CARGO_BUILD_TARGET"):
        raise ValueError("Unset CARGO_BUILD_TARGET to build for this computer.")
    out = ROOT / "target" / "trng-skill" / HOST
    h = stamp()

    def run(*args):
        subprocess.run(args, cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                       stdout=sys.stderr, check=True)

    run("cargo", "build", "--release", "--bin", "trng", "--locked",
        "--no-default-features", "--target-dir", str(out))
    CACHE.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".build-", dir=CACHE) as tmp:
        stage = Path(tmp)
        shutil.copyfile(out / "release" / BINARY, stage / BINARY)
        (stage / BINARY).chmod(0o755)
        if MAC:
            run("xcrun", "swiftc", "-O", "-swift-version", "5", "-parse-as-library",
                "-warnings-as-errors", "macOS/Sensors.swift", "macOS/SensorMain.swift",
                "-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist",
                "-Xlinker", "Resources/SensorInfo.plist", "-o", str(stage / "trng-sensor"))
            for filename, ident in zip(FILES, ("core", "sensor")):
                run("/usr/bin/codesign", "--force", "--sign", "-", "--timestamp=none",
                    "--identifier", f"org.radium.TrueRandomNumberGenerator.{ident}",
                    str(stage / filename))
                run("/usr/bin/codesign", "--verify", "--strict", str(stage / filename))
        if h != stamp():
            raise ValueError("Engine source changed during the build. Build again.")
        (stage / "build.sha256").write_text(manifest(stage, h), encoding="ascii")
        for name in [*FILES, "build.sha256"]:
            os.replace(stage / name, CACHE / name)


def execute(command, data):
    proc = subprocess.run([str(CACHE / BINARY), command, "-"], input=data,
                          stdout=subprocess.PIPE, check=True)
    return proc.stdout


def draw(args):
    if not 1 <= len(args) <= 2:
        raise ValueError("Use draw NEW_DIRECTORY [request.json|-].")
    directory = Path(args[0]).absolute()
    if directory.exists() or directory.is_symlink():
        raise ValueError("Choose a new output directory. Existing results are never overwritten.")
    if not directory.parent.is_dir():
        raise ValueError("The parent of the requested output directory must exist.")
    if len(args) == 2 and args[1] != "-":
        with open(args[1], "rb") as f:
            request = f.read(LIMIT + 1)
    else:
        if sys.stdin.isatty():
            raise ValueError("Supply a request file or pipe JSON to stdin.")
        request = sys.stdin.buffer.read(LIMIT + 1)
    if len(request) > LIMIT:
        raise ValueError("The request exceeds 32 MiB.")
    parsed = json.loads(request)
    if not isinstance(parsed, dict):
        raise ValueError("Expected a JSON object.")
    research = "kind" in parsed
    execute("plan" if research else "check", request)
    # Reserve the destination before opening any devices. A failure after a
    # completed draw leaves the original JSON available for investigation.
    directory.mkdir(mode=0o700)
    batch_path = directory / "batch.json"
    try:
        batch = execute("study" if research else "generate", request)
    except BaseException:
        try:
            directory.rmdir()  # Only an empty directory made by this call.
        except OSError:
            pass
        raise
    with batch_path.open("xb") as f:
        f.write(batch)
    saved = batch_path.read_bytes()
    check = json.loads(execute("verify", saved))
    if check.get("valid") is not True:
        raise ValueError("The saved batch failed verification.")
    csv = execute("export", saved)
    with (directory / "values.csv").open("xb") as f:
        f.write(csv)
    b = json.loads(saved)
    print(json.dumps(dict(directory=str(directory), kind=parsed.get("kind", parsed.get("distribution", "uniform")),
                          source=b["config"]["source"], used_bits=b["receipt"]["used_bits"],
                          **check), ensure_ascii=True))


def main():
    args = sys.argv[1:]
    if not args or args[0] in ("-h", "--help"):
        print(HELP)
        return 0
    if args == ["--build"]:
        build()
        if not ready():
            raise ValueError("Build verification failed.")
        print(CACHE / BINARY)
        return 0
    if not ready():
        build()
        if not ready():
            raise ValueError("Build verification failed.")
    if args[0] == "draw":
        draw(args[1:])
        return 0
    if os.name != "nt":
        os.execv(str(CACHE / BINARY), [str(CACHE / BINARY), *args])
    return subprocess.call([str(CACHE / BINARY), *args])


if __name__ == "__main__":
    try:
        sys.exit(main())
    except subprocess.CalledProcessError as err:
        sys.exit(err.returncode or 1)
    except (OSError, ValueError) as err:
        sys.exit(str(err))
