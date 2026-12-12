#!/usr/bin/env bash
set -euo pipefail

# Build Android native shared libraries into jniLibs for Gradle / AAR packaging.
# Usage: ./scripts/build_android.sh [package] [jni_libs_dir]

PKG="${1:-lobo}"
OUT_DIR="${2:-target/android-dist/jniLibs}"

if command -v cargo-ndk >/dev/null 2>&1; then
  echo "==> Building ${PKG} for arm64-v8a and x86_64 via cargo-ndk..."
  cargo ndk -t arm64-v8a -t x86_64 -o "${OUT_DIR}" build --release -p "${PKG}" --features android
  echo "==> Output in ${OUT_DIR}"
else
  echo "==> cargo-ndk not found; running cargo check for aarch64-linux-android..."
  cargo check --target aarch64-linux-android -p "${PKG}" --features android
fi
