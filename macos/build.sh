#!/bin/bash
# Build Quack.app for macOS: quack-core as a static library through quack-ffi,
# its Swift bindings, the Swift app, and the bundle with fonts and brand art.
# Output: macos/build/Quack.app (ad-hoc signed; not notarized).
#
# UNIVERSAL=1 ./build.sh   builds a universal app (arm64 + x86_64) that runs on
#                          Apple silicon and Intel Macs: the Rust library is built
#                          for both targets and joined with lipo, and Swift builds
#                          both architectures. Needs the two Rust targets (this
#                          script adds them with rustup). The default (UNIVERSAL
#                          unset or 0) builds for this Mac's architecture only.
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(cd .. && pwd)
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
rm -rf build/gen build/ffi && mkdir -p build/gen build/ffi Sources/Quack/Generated

if [ "${UNIVERSAL:-0}" = 1 ]; then
    TRIPLES="aarch64-apple-darwin x86_64-apple-darwin"
    SWIFT_ARCHS="--arch arm64 --arch x86_64"
    if command -v rustup >/dev/null; then rustup target add $TRIPLES; fi
    LIBS=""
    for t in $TRIPLES; do
        cargo build --manifest-path "$ROOT/Cargo.toml" -q -p quack-ffi --release --target "$t"
        LIBS="$LIBS $TARGET/$t/release/libquack_ffi.a"
    done
    # The bindings are the same for both architectures; read them from the one this Mac runs.
    HOST=$(rustc -vV | sed -n 's/^host: //p')
    DYLIB="$TARGET/$HOST/release/libquack_ffi.dylib"
else
    SWIFT_ARCHS=""
    cargo build --manifest-path "$ROOT/Cargo.toml" -q -p quack-ffi --release
    DYLIB="$TARGET/release/libquack_ffi.dylib"
fi

cargo run --manifest-path "$ROOT/Cargo.toml" -q -p quack-ffi --features bindgen --bin uniffi-bindgen -- \
    generate --library "$DYLIB" --language swift --out-dir build/gen
# Only the static library goes on the link path, so the app has no dylib to ship.
if [ "${UNIVERSAL:-0}" = 1 ]; then
    lipo -create $LIBS -output build/ffi/libquack_ffi.a
else
    cp "$TARGET/release/libquack_ffi.a" build/ffi/
fi
cp build/gen/quack_ffiFFI.h Sources/quack_ffiFFI/
cp build/gen/quack_ffi.swift Sources/Quack/Generated/

swift build -c release $SWIFT_ARCHS

APP=build/Quack.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Fonts" "$APP/Contents/Resources/Art"
cp "$(swift build -c release $SWIFT_ARCHS --show-bin-path)/Quack" "$APP/Contents/MacOS/Quack"
cp Info.plist "$APP/Contents/"
cp "$ROOT"/crates/quack-overlay/assets/fonts/*.ttf "$ROOT"/crates/quack-overlay/assets/fonts/OFL.txt "$APP/Contents/Resources/Fonts/"
cp "$ROOT"/brand/logo/quack-mark.svg "$APP/Contents/Resources/Art/"
swift tools/make-icon.swift "$ROOT/brand/logo/quack-mark.svg" build/AppIcon.iconset
iconutil -c icns build/AppIcon.iconset -o "$APP/Contents/Resources/AppIcon.icns"
codesign --force --sign - "$APP"
echo "Built $PWD/$APP"
