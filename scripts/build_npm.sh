#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-$ROOT_DIR/dist/npm}"
shift || true
EXTRA_CARGO_ARGS=("$@")

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}" \
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
NUM_JOBS="${NUM_JOBS:-2}" \
wasm-pack build "$ROOT_DIR/crates/boxselect-wasm" \
  --target web \
  --release \
  --no-gitignore \
  --out-name boxselect \
  --out-dir "$STAGE_DIR" \
  -- "${EXTRA_CARGO_ARGS[@]}"

cp "$ROOT_DIR/LICENSE" "$STAGE_DIR/LICENSE"
cp "$ROOT_DIR/README.md" "$STAGE_DIR/README.md"

node - "$STAGE_DIR/package.json" <<'NODE'
const fs = require("fs");
const pkgPath = process.argv[2];
const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
pkg.name = "boxselect";
pkg.homepage = "https://jsoma.github.io/boxselect/";
pkg.repository = { type: "git", url: "https://github.com/jsoma/boxselect.git" };
pkg.sideEffects = false;
pkg.files = Array.from(new Set([...(pkg.files || []), "LICENSE", "README.md"]));
fs.writeFileSync(pkgPath, JSON.stringify(pkg, null, 2) + "\n");
NODE

mkdir -p "$OUT_DIR"
for f in LICENSE README.md package.json boxselect.js boxselect.d.ts boxselect_bg.wasm boxselect_bg.wasm.d.ts; do
  if [ -f "$STAGE_DIR/$f" ]; then
    cp "$STAGE_DIR/$f" "$OUT_DIR/$f"
  fi
done

# Keep the browser demo runtime synced with just JS + WASM (no duplicate README/package files)
mkdir -p "$ROOT_DIR/demo/pkg"
cp "$STAGE_DIR/boxselect.js" "$ROOT_DIR/demo/pkg/boxselect.js"
cp "$STAGE_DIR/boxselect_bg.wasm" "$ROOT_DIR/demo/pkg/boxselect_bg.wasm"

echo "Built npm package in $OUT_DIR:"
npm pack --dry-run "$OUT_DIR"
