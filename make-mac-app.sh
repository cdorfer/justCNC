#!/bin/bash
# Builds justCNC.app for this Mac, or with --universal for Apple and Intel processors. Needs Rust (https://rustup.rs) and Xcode command line tools.
set -euo pipefail
cd "$(dirname "$0")"
[ "$(uname)" = Darwin ] || { echo "Please run this on your Mac."; exit 1; }
xcode-select -p >/dev/null 2>&1 || { echo "Run 'xcode-select --install' first, then try again."; exit 1; }
export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || { echo "Install Rust from https://rustup.rs first, then try again."; exit 1; }
export MACOSX_DEPLOYMENT_TARGET=12.0
if [ "${1:-}" = --universal ]; then
  PROGRAMS=()
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target add "$t"
    cargo build --release --locked --target-dir target --target "$t"
    PROGRAMS+=("target/$t/release/justcnc")
  done
else
  cargo build --release --locked --target-dir target
  PROGRAMS=(target/release/justcnc)
fi
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
[ -n "$VERSION" ] || { echo "No version found in Cargo.toml."; exit 1; }
APP="target/justCNC.app"
rm -rf "$APP" # nothing left over from an earlier build
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
# All icon sizes from one picture.
ICONS="target/justCNC.iconset"
mkdir -p "$ICONS"
for n in 16 32 128 256 512; do
  sips -z $n $n assets/logo-mac.png --out "$ICONS/icon_${n}x${n}.png" >/dev/null
  sips -z $((n * 2)) $((n * 2)) assets/logo-mac.png --out "$ICONS/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$ICONS" -o "$APP/Contents/Resources/justCNC.icns"
lipo -create "${PROGRAMS[@]}" -output "$APP/Contents/MacOS/justcnc"
cp LICENSE THIRD-PARTY-LICENSES.txt "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>justCNC</string>
<key>CFBundleIdentifier</key><string>local.justcnc</string>
<key>CFBundleExecutable</key><string>justcnc</string>
<key>CFBundleIconFile</key><string>justCNC</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
codesign --force --sign - "$APP"
echo "Done: $PWD/$APP  (drag it into Applications)"
[ -n "${CI:-}" ] || open -R "$APP"
