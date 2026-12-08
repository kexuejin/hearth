#!/usr/bin/env bash
# 生成 Hearth 的 Kotlin Multiplatform uniffi 绑定（含 nativeMain / cinterop 头）。
# 1:1 复刻 luciola/scripts/generate-kmp-bindings.sh 规范：
#   - 使用 gobley-uniffi-bindgen 0.3.7（精确匹配 uniffi = 0.29.4）
#   - 扁平配置 bindings/hearth-kmp/gobley-uniffi.toml（不写 [bindings.kotlin] 段）
#   - 自动解析 cargo metadata 的 target_directory（兼容共享 target-dir）
#
# 用法：./scripts/generate-kmp-bindings.sh [输出目录，默认 bindings/hearth-kmp/src/uniffiKmp]
set -euo pipefail
cd "$(dirname "$0")/.."

OUT="${1:-bindings/hearth-kmp/src/uniffiKmp}"
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR="${HEARTH_TARGET_DIR:-}"
fi
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR=$(cargo metadata --format-version 1 --no-deps 2>/dev/null \
    | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
fi
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR="$(pwd)/target"
fi
export CARGO_TARGET_DIR

case "$(uname -s)" in
  Darwin) CDYLIB="$CARGO_TARGET_DIR/release/libhearth_uniffi.dylib" ;;
  Linux)  CDYLIB="$CARGO_TARGET_DIR/release/libhearth_uniffi.so" ;;
  *)      CDYLIB="$CARGO_TARGET_DIR/release/hearth_uniffi.dll" ;;
esac

CONFIG="bindings/hearth-kmp/gobley-uniffi.toml"

if ! command -v gobley-uniffi-bindgen >/dev/null 2>&1; then
  echo "gobley-uniffi-bindgen not found. Install with:" >&2
  echo "  cargo install --bin gobley-uniffi-bindgen gobley-uniffi-bindgen@0.3.7" >&2
  exit 1
fi

echo "==> [1/2] Building hearth-uniffi cdylib (release, zero tokio)..."
CARGO_TARGET_DIR="$CARGO_TARGET_DIR" cargo build --release -p hearth-uniffi --lib
test -f "$CDYLIB" || { echo "cdylib missing: $CDYLIB" >&2; exit 1; }

echo "==> [2/2] Generating Kotlin Multiplatform bindings -> $OUT"
rm -rf "$OUT"
gobley-uniffi-bindgen --library --crate hearth_uniffi \
  --config "$CONFIG" \
  --out-dir "$OUT" \
  "$CDYLIB"

mkdir -p "$OUT/nativeInterop"
cat <<'EOF' > "$OUT/nativeInterop/hearth_uniffi.def"
headers = hearth_uniffi.h
package = uniffi.hearth_uniffi.cinterop
staticLibraries = libhearth_uniffi.a
EOF

NATIVE="$OUT/nativeMain/kotlin/uniffi/hearth_uniffi/hearth_uniffi.native.kt"
COMMON="$OUT/commonMain/kotlin/uniffi/hearth_uniffi/hearth_uniffi.common.kt"
HEADER="$OUT/nativeInterop/cinterop/headers/hearth_uniffi/hearth_uniffi.h"
for f in "$COMMON" "$NATIVE" "$HEADER"; do
  test -f "$f" || { echo "missing generated file: $f" >&2; exit 1; }
done
grep -q 'kotlinx.cinterop' "$NATIVE" \
  || { echo "nativeMain does not use cinterop — iOS would not work" >&2; exit 1; }

mkdir -p "bindings/hearth-kmp/build/native/host"
cp "$CDYLIB" "bindings/hearth-kmp/build/native/host/"

echo "OK: $(find "$OUT" -type f | wc -l | tr -d ' ') files under $OUT"
