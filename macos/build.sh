#!/bin/bash
# Build Quack.app for macOS: quack-core as a static library through quack-ffi,
# its Swift bindings, the Swift app, and the bundle with fonts and brand art.
# Output: macos/build/Quack.app (ad-hoc signed; not notarized).
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd .. && pwd)
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}

cargo build --manifest-path "$ROOT/Cargo.toml" -q -p quack-ffi --release
rm -rf build/gen build/ffi && mkdir -p build/gen build/ffi Sources/Quack/Generated
cargo run --manifest-path "$ROOT/Cargo.toml" -q -p quack-ffi --features bindgen --bin uniffi-bindgen -- \
    generate --library "$TARGET/release/libquack_ffi.dylib" --language swift --out-dir build/gen
# Only the static library goes on the link path, so the app has no dylib to ship.
cp "$TARGET/release/libquack_ffi.a" build/ffi/
cp build/gen/quack_ffiFFI.h Sources/quack_ffiFFI/
cp build/gen/quack_ffi.swift Sources/Quack/Generated/

swift build -c release

APP=build/Quack.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Fonts" "$APP/Contents/Resources/Art"
cp "$(swift build -c release --show-bin-path)/Quack" "$APP/Contents/MacOS/Quack"
cp Info.plist "$APP/Contents/"
cp "$ROOT"/crates/quack-overlay/assets/fonts/*.ttf "$ROOT"/crates/quack-overlay/assets/fonts/OFL.txt "$APP/Contents/Resources/Fonts/"
cp "$ROOT"/brand/mascot/*.svg "$ROOT"/brand/logo/quack-mark.svg "$APP/Contents/Resources/Art/"
swift tools/make-icon.swift "$ROOT/brand/logo/quack-mark.svg" build/AppIcon.iconset
iconutil -c icns build/AppIcon.iconset -o "$APP/Contents/Resources/AppIcon.icns"
codesign --force --sign - "$APP"
echo "Built $PWD/$APP"
