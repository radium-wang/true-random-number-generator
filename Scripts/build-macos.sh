#!/bin/bash
# Usage: bash Scripts/build-macos.sh [--universal] [output directory]
set -euo pipefail
name="True Random Number Generator"
id="org.radium.TrueRandomNumberGenerator"
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
universal=0
if [[ $# -gt 0 && $1 == --universal ]]; then universal=1; shift; fi
if [[ $# -gt 1 ]]; then
  printf 'Usage: %s [--universal] [output directory]\n' "$0" >&2
  exit 2
fi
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
mkdir -p "$CARGO_TARGET_DIR"
staging=$(mktemp -d "$CARGO_TARGET_DIR/trng-macos.XXXXXXXX")
app="$staging/$name.app"
bin="$app/Contents/MacOS"
res="$app/Contents/Resources"
mkdir -p "$bin" "$res" "$staging/AppIcon.iconset"
cp Resources/Info.plist "$app/Contents/Info.plist"
for locale in en zh-Hans; do
  dir="$res/$locale.lproj"
  mkdir -p "$dir"
  for file in Resources/"$locale".lproj/*.strings; do
    plutil -lint "$file"
    cp "$file" "$dir/"
  done
done
plutil -lint Resources/SensorInfo.plist "$app/Contents/Info.plist"
xcrun swift Scripts/Icon.swift "$staging/AppIcon.iconset"
iconutil -c icns -o "$res/AppIcon.icns" "$staging/AppIcon.iconset"

sources=()
for path in macOS/*.swift; do
  if [[ "$path" != macOS/SensorMain.swift ]]; then sources+=("$path"); fi
done

compile_swift_programs() {
  local dest=$1
  local arch=$2
  local flags=(-O -swift-version 5 -parse-as-library -warnings-as-errors)
  if [[ -n "$arch" ]]; then flags+=(-target "$arch-apple-macos14.0"); fi
  xcrun swiftc "${flags[@]}" macOS/Sensors.swift macOS/SensorMain.swift \
    -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist \
    -Xlinker Resources/SensorInfo.plist -o "$dest/trng-sensor"
  xcrun swiftc "${flags[@]}" "${sources[@]}" -o "$dest/TRNGMac"
}

if [[ "$universal" == 1 ]]; then
  for arch in arm64 x86_64; do
    if [[ "$arch" == arm64 ]]; then rust=aarch64; else rust=x86_64; fi
    triple="$rust-apple-darwin"
    mkdir -p "$staging/$arch"
    cargo build --release --locked --bin trng --target "$triple"
    cp "$CARGO_TARGET_DIR/$triple/release/trng" "$staging/$arch/trng"
    compile_swift_programs "$staging/$arch" "$arch"
  done
  for file in TRNGMac trng trng-sensor; do
    xcrun lipo -create "$staging/arm64/$file" "$staging/x86_64/$file" -output "$bin/$file"
    for arch in arm64 x86_64; do xcrun lipo "$bin/$file" -verify_arch "$arch"; done
  done
  python3 Scripts/notices.py --remote --target aarch64-apple-darwin --target x86_64-apple-darwin "$res"
else
  cargo build --release --locked --bin trng
  cp "$CARGO_TARGET_DIR/release/trng" "$bin/trng"
  compile_swift_programs "$bin" ""
  python3 Scripts/notices.py --remote "$res"
fi
codesign --force --sign - --timestamp=none --identifier "$id.core" "$bin/trng"
codesign --force --sign - --timestamp=none --identifier "$id.sensor" "$bin/trng-sensor"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict --all-architectures "$app"
mv -n "$app" "$result"
[[ ! -d "$app" ]] || exit 1
codesign --verify --deep --strict --all-architectures "$result"
printf '%s\n' "$result"
