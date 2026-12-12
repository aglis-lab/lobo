#!/usr/bin/env bash
set -euo pipefail

# Build a size-optimized WebAssembly bundle for a Lobo web crate.
# Usage: ./scripts/build_web.sh [package] [out_dir]

PKG="${1:-lobo}"
OUT_DIR="${2:-target/web-dist}"

echo "==> Building ${PKG} for wasm32-unknown-unknown (profile: wasm-release)..."
cargo build \
  --target wasm32-unknown-unknown \
  --profile wasm-release \
  -p "${PKG}"

mkdir -p "${OUT_DIR}"
WASM_FILE="$(find target/wasm32-unknown-unknown/wasm-release -maxdepth 1 -name '*.wasm' | head -n 1 || true)"
if [[ -z "${WASM_FILE}" ]]; then
  echo "Note: ${PKG} is a library crate without a cdylib wasm artifact; pass a cdylib app package to run wasm-bindgen."
  exit 0
fi

if command -v wasm-bindgen >/dev/null 2>&1; then
  wasm-bindgen --target web --out-dir "${OUT_DIR}" "${WASM_FILE}"
fi

if command -v wasm-opt >/dev/null 2>&1; then
  for f in "${OUT_DIR}"/*.wasm; do
    wasm-opt -Oz -o "${f}.opt" "${f}"
    mv "${f}.opt" "${f}"
  done
fi

echo "==> Bundle sizes:"
ls -lh "${OUT_DIR}"/*.wasm 2>/dev/null || true
if command -v gzip >/dev/null 2>&1; then
  for f in "${OUT_DIR}"/*.wasm; do
    echo "gzipped $(basename "${f}"): $(gzip -c "${f}" | wc -c) bytes"
  done
fi
