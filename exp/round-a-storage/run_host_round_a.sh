#!/bin/sh
# run_host_round_a.sh - portable host runner for exp/round-a-storage
# Works on macOS (APFS) and FreeBSD 15.2 (ZFS). POSIX sh only.
#
# Usage: ./run_host_round_a.sh [output_dir]
#   output_dir defaults to ./host-output
#   Environment overrides:
#     WORK_BASE  parent directory for scratch data (default: ${TMPDIR:-/tmp}/honk-round-a)
#
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$SCRIPT_DIR"

OUT_DIR=${1:-"$SCRIPT_DIR/host-output"}
WORK_BASE=${WORK_BASE:-"${TMPDIR:-/tmp}/honk-round-a"}
WORK_DIR="$WORK_BASE/work-$$"
mkdir -p "$OUT_DIR" "$WORK_BASE"
rm -rf "$WORK_DIR"
mkdir -p "$WORK_DIR"

OS_NAME=$(uname -s)
ENV_FILE="$OUT_DIR/host-env-${OS_NAME}.txt"
BIN="$SCRIPT_DIR/target/release/honk-round-a-storage"
RESULTS_JSON="$OUT_DIR/round_a_results.json"

# --- Capture OS / filesystem properties -------------------------------------
{
  echo "captured_at_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "uname=$(uname -a)"
  echo "rustc:"
  rustc -vV
  echo "cargo:"
  cargo -V
  echo "--- filesystem ---"
  if [ "$OS_NAME" = "Darwin" ]; then
    echo "type=APFS"
    diskutil info / | grep -E 'File System Personality|Type \(Bundle\)|Name \(User Visible\)|Owners|Allocation Block Size|Volume Read-Only|Solid State|Device Block Size' || true
  elif [ "$OS_NAME" = "FreeBSD" ]; then
    echo "type=ZFS"
    zfs list -o name,mountpoint,sync,recordsize,compression,atime || true
    echo "--- zpool status ---"
    zpool status || true
  else
    echo "type=unknown"
    df -T / 2>/dev/null || df -h / || true
  fi
} > "$ENV_FILE"

# --- Build and run ----------------------------------------------------------
cargo build --release

# Fresh output JSON each run; work dir is per-invocation to avoid stale state.
rm -f "$RESULTS_JSON"
"$BIN" --run-all --work-dir "$WORK_DIR" --out-json "$RESULTS_JSON"

# Record artifact metadata next to results.
{
  echo "binary_bytes=$(wc -c < "$BIN" | tr -d ' ')"
  echo "binary_sha256=$(shasum -a 256 "$BIN" 2>/dev/null | awk '{print $1}' || sha256sum "$BIN" | awk '{print $1}')"
  echo "results_bytes=$(wc -c < "$RESULTS_JSON" | tr -d ' ')"
  echo "results_sha256=$(shasum -a 256 "$RESULTS_JSON" 2>/dev/null | awk '{print $1}' || sha256sum "$RESULTS_JSON" | awk '{print $1}')"
} > "$OUT_DIR/artifact-meta.txt"

# Clean scratch work dir after successful run.
rm -rf "$WORK_DIR"

echo "OK: $RESULTS_JSON"
echo "ENV: $ENV_FILE"
echo "META: $OUT_DIR/artifact-meta.txt"
