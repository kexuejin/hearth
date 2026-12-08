#!/usr/bin/env bash
# Build HearthFFI.xcframework (iOS device + iOS Simulator) and generate Swift UniFFI bindings
# for Apple SwiftPM consumers (e.g. Firefly iOS).
set -euo pipefail
cd "$(dirname "$0")/.."

OUT_DIR="${1:-build/apple}"
SWIFT_OUT="Sources/Hearth"
XCFRAMEWORK="HearthFFI.xcframework"

if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$(cargo metadata --format-version 1 --no-deps 2>/dev/null \
    | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
fi
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(pwd)/target}"
export CARGO_TARGET_DIR

echo "==> [1/4] Building host cdylib + generating Swift UniFFI bindings..."
cargo build --release -p hearth-uniffi --lib
mkdir -p "$OUT_DIR/headers" "$SWIFT_OUT"
cargo run --release -p hearth-uniffi --features cli --bin uniffi-bindgen -- \
  generate --library "$CARGO_TARGET_DIR/release/libhearth_uniffi.dylib" \
  --language swift \
  --out-dir "$OUT_DIR/generated"

cp "$OUT_DIR/generated/hearth_uniffi.swift" "$SWIFT_OUT/HearthFFI.swift"
cp "$OUT_DIR/generated/hearth_uniffiFFI.h" "$OUT_DIR/headers/"
cp "$OUT_DIR/generated/hearth_uniffiFFI.modulemap" "$OUT_DIR/headers/module.modulemap"

echo "==> [2/4] Building iOS arm64 staticlib..."
cargo build --release -p hearth-uniffi --lib --target aarch64-apple-ios

echo "==> [3/4] Building iOS Simulator arm64 staticlib..."
cargo build --release -p hearth-uniffi --lib --target aarch64-apple-ios-sim

echo "==> [4/4] Packaging $XCFRAMEWORK..."
rm -rf "$XCFRAMEWORK"
xcodebuild -create-xcframework \
  -library "$CARGO_TARGET_DIR/aarch64-apple-ios/release/libhearth_uniffi.a" \
  -headers "$OUT_DIR/headers" \
  -library "$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release/libhearth_uniffi.a" \
  -headers "$OUT_DIR/headers" \
  -output "$XCFRAMEWORK"

echo "OK: packaged $XCFRAMEWORK and Swift bindings in $SWIFT_OUT/"
