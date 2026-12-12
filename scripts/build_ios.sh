#!/usr/bin/env bash
set -euo pipefail

# Build static libraries for iOS device + simulator and package Lobo.xcframework.
# Usage: ./scripts/build_ios.sh [package] [out_dir]

PKG="${1:-lobo}"
OUT_DIR="${2:-target/ios-dist}"
LIB_NAME="lib${PKG//-/_}.a"

echo "==> Building ${PKG} for iOS device (aarch64-apple-ios)..."
cargo build --release --target aarch64-apple-ios -p "${PKG}"

echo "==> Building ${PKG} for iOS simulator (aarch64-apple-ios-sim)..."
cargo build --release --target aarch64-apple-ios-sim -p "${PKG}"

mkdir -p "${OUT_DIR}"
DEV_LIB="target/aarch64-apple-ios/release/${LIB_NAME}"
SIM_LIB="target/aarch64-apple-ios-sim/release/${LIB_NAME}"

if [[ -f "${DEV_LIB}" && -f "${SIM_LIB}" ]] && command -v xcodebuild >/dev/null 2>&1; then
  rm -rf "${OUT_DIR}/Lobo.xcframework"
  xcodebuild -create-xcframework \
    -library "${DEV_LIB}" -headers include \
    -library "${SIM_LIB}" -headers include \
    -output "${OUT_DIR}/Lobo.xcframework"
  echo "==> Packaged ${OUT_DIR}/Lobo.xcframework"
else
  echo "==> Built iOS targets (add crate-type = [\"staticlib\"] on your iOS app crate to package .xcframework)."
fi
