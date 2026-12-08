#!/usr/bin/env bash
# Build hearth-uniffi for Android (arm64-v8a) and publish hearth-kmp to Maven Local (~/.m2).
# Aligned 1:1 with luciola/scripts/publish-maven-local.sh:
#   - Refuses dirty working trees by default (override: HEARTH_ALLOW_DIRTY_PUBLISH=1)
#   - Supports --check preflight mode without building or writing to ~/.m2
#   - Verifies the published AAR embeds libhearth_uniffi.so with matching SHA-256
set -euo pipefail
cd "$(dirname "$0")/.."

KMP="bindings/hearth-kmp"
SO_DIR="$KMP/src/androidMain/jniLibs/arm64-v8a"
GRADLEW="${HEARTH_GRADLEW:-/Volumes/Kapp/source/tenon/gradlew}"

DIRTY=$(git status --porcelain --untracked-files=no 2>/dev/null || true)
if [ -n "$DIRTY" ]; then
  echo "Refusing to publish: the working tree has uncommitted changes." >&2
  printf '%s\n' "$DIRTY" | sed 's/^/  /' >&2
  echo "  Commit or stash first, or set HEARTH_ALLOW_DIRTY_PUBLISH=1 to override." >&2
  if [ -z "${HEARTH_ALLOW_DIRTY_PUBLISH:-}" ]; then
    exit 1
  fi
  echo "  HEARTH_ALLOW_DIRTY_PUBLISH=1 — continuing with untraceable sources." >&2
fi
SRC_SHA=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
VERSION=$(grep -m1 '^version = ' "$KMP/build.gradle.kts" | sed 's/.*"\(.*\)".*/\1/')
echo "Source: $SRC_SHA${DIRTY:+ (dirty)} | Version: $VERSION"

if [ "${1:-}" = "--check" ]; then
  echo "Preflight OK: would publish io.github.kexuejin:hearth:$VERSION from $SRC_SHA${DIRTY:+ + uncommitted changes}"
  exit 0
fi

echo "==> [1/4] Refreshing KMP UniFFI bindings..."
bash scripts/generate-kmp-bindings.sh

echo "==> [2/4] Building hearth-uniffi for Android (arm64-v8a, release, zero tokio)..."
if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "cargo-ndk not found. Install with: cargo install cargo-ndk" >&2
  exit 1
fi
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
cargo ndk -t arm64-v8a -o "$KMP/src/androidMain/jniLibs" build --release -p hearth-uniffi --lib
test -f "$SO_DIR/libhearth_uniffi.so" || { echo ".so missing after build: $SO_DIR/libhearth_uniffi.so" >&2; exit 1; }

echo "==> [3/4] Publishing hearth-kmp to Maven Local (~/.m2)..."
EXTRA_ARGS=()
if [ "${HEARTH_OFFLINE:-0}" = "1" ]; then
  EXTRA_ARGS+=(--offline)
fi
(cd "$KMP" && "$GRADLEW" publishToMavenLocal --no-daemon -q ${EXTRA_ARGS[@]+"${EXTRA_ARGS[@]}"})

echo "==> [4/4] Verifying published AAR embeds matching libhearth_uniffi.so..."
AAR="$HOME/.m2/repository/io/github/kexuejin/hearth-android/$VERSION/hearth-android-$VERSION.aar"
if [ ! -f "$AAR" ]; then
  echo "Publish produced no Android AAR at $AAR" >&2
  exit 1
fi
if ! unzip -l "$AAR" | grep -q "jni/arm64-v8a/libhearth_uniffi.so"; then
  echo "Published AAR does NOT contain jni/arm64-v8a/libhearth_uniffi.so: $AAR" >&2
  exit 1
fi

TMP_SO=$(mktemp)
trap 'rm -f "$TMP_SO"' EXIT
unzip -p "$AAR" jni/arm64-v8a/libhearth_uniffi.so > "$TMP_SO"
if command -v shasum >/dev/null 2>&1; then
  AAR_SHA=$(shasum -a 256 "$TMP_SO" | awk '{print $1}')
  SO_SHA=$(shasum -a 256 "$SO_DIR/libhearth_uniffi.so" | awk '{print $1}')
else
  AAR_SHA=$(sha256sum "$TMP_SO" | awk '{print $1}')
  SO_SHA=$(sha256sum "$SO_DIR/libhearth_uniffi.so" | awk '{print $1}')
fi
if [ "$AAR_SHA" != "$SO_SHA" ]; then
  echo "AAR .so SHA-256 mismatch!" >&2
  echo "  aar:     $AAR_SHA" >&2
  echo "  jniLibs: $SO_SHA" >&2
  exit 1
fi

echo "OK: $AAR embeds jni/arm64-v8a/libhearth_uniffi.so (sha256 $SO_SHA)"
echo "Consumers (Tenon / Yuji / Firefly Android):"
echo "  implementation(\"io.github.kexuejin:hearth:$VERSION\")"
