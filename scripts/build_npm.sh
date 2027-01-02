#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/dist/npm}"
shift || true
EXTRA_CARGO_ARGS=("$@")

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

# 1. Core selector engine (~0.5 MB compressed, zero PDF dependencies).
CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}" \
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
NUM_JOBS="${NUM_JOBS:-2}" \
wasm-pack build "$ROOT_DIR/crates/boxselect-wasm" \
  --target web \
  --release \
  --no-gitignore \
  --out-name boxselect_core \
  --out-dir "$STAGE_DIR" \
  -- "${EXTRA_CARGO_ARGS[@]}"

# Keep core wasm filename stable (`boxselect_bg.wasm`) while core JS sits behind our thin wrapper.
mv "$STAGE_DIR/boxselect_core_bg.wasm" "$STAGE_DIR/boxselect_bg.wasm"
if [ -f "$STAGE_DIR/boxselect_core_bg.wasm.d.ts" ]; then
  mv "$STAGE_DIR/boxselect_core_bg.wasm.d.ts" "$STAGE_DIR/boxselect_bg.wasm.d.ts"
fi
sed -i 's/boxselect_core_bg\.wasm/boxselect_bg.wasm/g' "$STAGE_DIR/boxselect_core.js"
if [ -f "$STAGE_DIR/boxselect_core.d.ts" ]; then
  sed -i 's/boxselect_core_bg\.wasm/boxselect_bg.wasm/g' "$STAGE_DIR/boxselect_core.d.ts"
fi

# 2. Optional lazy-loaded PDF reader (`boxselect_pdf.wasm`, only fetched when `open()` is called).
CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}" \
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
NUM_JOBS="${NUM_JOBS:-2}" \
cargo build \
  --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p boxselect-pdf-wasm \
  --target wasm32-unknown-unknown \
  --release \
  "${EXTRA_CARGO_ARGS[@]}"

RAW_PDF_WASM="$ROOT_DIR/target/wasm32-unknown-unknown/release/boxselect_pdf_wasm.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Oz "$RAW_PDF_WASM" -o "$STAGE_DIR/boxselect_pdf.wasm"
else
  cp "$RAW_PDF_WASM" "$STAGE_DIR/boxselect_pdf.wasm"
fi

# 3. Thin ESM wrappers (`boxselect.js` re-exports core + dynamic-imports `./pdf.js` only on `open()`).
cp "$ROOT_DIR/js/boxselect.js" "$STAGE_DIR/boxselect.js"
cp "$ROOT_DIR/js/boxselect.d.ts" "$STAGE_DIR/boxselect.d.ts"
cp "$ROOT_DIR/js/pdf.js" "$STAGE_DIR/pdf.js"
cp "$ROOT_DIR/js/pdf.d.ts" "$STAGE_DIR/pdf.d.ts"
cp "$ROOT_DIR/LICENSE" "$STAGE_DIR/LICENSE"
cp "$ROOT_DIR/README.md" "$STAGE_DIR/README.md"

node - "$STAGE_DIR/package.json" <<'NODE'
const fs = require("fs");
const pkgPath = process.argv[2];
const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
pkg.name = "boxselect";
pkg.main = "boxselect.js";
pkg.types = "boxselect.d.ts";
pkg.exports = {
  ".": {
    types: "./boxselect.d.ts",
    import: "./boxselect.js",
  },
  "./pdf": {
    types: "./pdf.d.ts",
    import: "./pdf.js",
  },
};
pkg.homepage = "https://jsoma.github.io/boxselect/";
pkg.repository = { type: "git", url: "https://github.com/jsoma/boxselect.git" };
pkg.sideEffects = false;
pkg.files = [
  "boxselect.js",
  "boxselect.d.ts",
  "boxselect_core.js",
  "boxselect_core.d.ts",
  "boxselect_bg.wasm",
  "boxselect_bg.wasm.d.ts",
  "pdf.js",
  "pdf.d.ts",
  "boxselect_pdf.wasm",
  "LICENSE",
  "README.md",
];
fs.writeFileSync(pkgPath, JSON.stringify(pkg, null, 2) + "\n");
NODE

mkdir -p "$OUT_DIR"
for f in LICENSE README.md package.json boxselect.js boxselect.d.ts boxselect_core.js boxselect_core.d.ts boxselect_bg.wasm boxselect_bg.wasm.d.ts pdf.js pdf.d.ts boxselect_pdf.wasm; do
  if [ -f "$STAGE_DIR/$f" ]; then
    cp "$STAGE_DIR/$f" "$OUT_DIR/$f"
  fi
done

# Keep the browser demo runtime synced with core JS + WASM (no 6.4MB PDF reader in demo/pkg until needed)
mkdir -p "$ROOT_DIR/demo/pkg"
for f in boxselect.js boxselect_core.js boxselect_bg.wasm; do
  cp "$STAGE_DIR/$f" "$ROOT_DIR/demo/pkg/$f"
done

echo "Built npm package in $OUT_DIR:"
npm pack --dry-run "$OUT_DIR"
