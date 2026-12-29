#!/bin/bash
# Usage: bash Scripts/build-macos.sh [output directory]
set -euo pipefail
name="True Random Number Generator"
id="org.radium.TrueRandomNumberGenerator"
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
if [[ $# -gt 1 ]]; then printf 'Usage: %s [output directory]\n' "$0" >&2; exit 2; fi
if [[ $# -eq 1 ]]; then out=$1; else out="$root/dist"; fi
mkdir -p "$out"
out=$(cd -- "$out" && pwd)
result="$out/$name.app"
if [[ -e "$result" || -L "$result" ]]; then
  printf 'App exists at %s. Choose another output directory.\n' "$result" >&2
  exit 1
fi
cd "$root"
export MACOSX_DEPLOYMENT_TARGET=14.0
if [[ -z "${CARGO_TARGET_DIR:-}" ]]; then export CARGO_TARGET_DIR="$root/target"; fi
cargo build --release --locked --bin trng
staging=$(mktemp -d "$CARGO_TARGET_DIR/trng-macos.XXXXXXXX")
app="$staging/$name.app"
bin="$app/Contents/MacOS"
res="$app/Contents/Resources"
mkdir -p "$bin" "$res" "$staging/AppIcon.iconset"
cp Resources/Info.plist "$app/Contents/Info.plist"
plutil -lint Resources/SensorInfo.plist "$app/Contents/Info.plist"
python3 Scripts/notices.py --remote "$res"
xcrun swift Scripts/Icon.swift "$staging/AppIcon.iconset"
iconutil -c icns -o "$res/AppIcon.icns" "$staging/AppIcon.iconset"

swift_flags=(-O -swift-version 5 -parse-as-library -warnings-as-errors)
xcrun swiftc "${swift_flags[@]}" macOS/Sensors.swift macOS/SensorMain.swift \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist \
  -Xlinker Resources/SensorInfo.plist -o "$bin/trng-sensor"
sources=()
for path in macOS/*.swift; do
  if [[ "$path" != macOS/SensorMain.swift ]]; then sources+=("$path"); fi
done
xcrun swiftc "${swift_flags[@]}" "${sources[@]}" -o "$bin/TRNGMac"
cp "$CARGO_TARGET_DIR/release/trng" "$bin/trng"
codesign --force --sign - --timestamp=none --identifier "$id.core" "$bin/trng"
codesign --force --sign - --timestamp=none --identifier "$id.sensor" "$bin/trng-sensor"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
mv -n "$app" "$result"
[[ ! -d "$app" ]] || exit 1
codesign --verify --deep --strict "$result"
printf '%s\n' "$result"
