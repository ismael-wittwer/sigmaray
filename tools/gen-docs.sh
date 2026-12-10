#!/usr/bin/env bash
# Regenerate the reference pages in docs/src/reference from the op registry and model catalog.
# CI fails when the committed files differ from this output.
set -euo pipefail
cd "$(dirname "$0")/.."

empty="$(mktemp -d)"
trap 'rm -rf "$empty"' EXIT
# Only built-in ops, independent of anything installed on this machine.
export SIGMARAY_PLUGIN_DIR="$empty/plugins" SIGMARAY_CONFIG_DIR="$empty/config" SIGMARAY_MODEL_DIR="$empty/models"

out=docs/src/reference
cargo run --locked -q -p sigmaray-cli -- docs ops -o "$out/ops.md" --overwrite
cargo run --locked -q -p sigmaray-cli -- docs models -o "$out/models.md" --overwrite
cargo run --locked -q -p sigmaray-cli -- openapi > "$out/openapi.json"
