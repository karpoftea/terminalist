#!/usr/bin/env bash
# Run instrumented tests once and report project-wide and diff coverage.
#
# Usage:
#   scripts/coverage.sh                 # print both numbers, always exit 0
#   scripts/coverage.sh --check          # also fail the build if either gate is missed
#   scripts/coverage.sh --check --base origin/main   # diff against a specific ref (default: main)
#
# Requires cargo-llvm-cov (https://github.com/taiki-e/cargo-llvm-cov) and, for
# --check, covgate (https://github.com/jesse-black/covgate) on PATH. See
# docs/DEVELOPMENT.md for install instructions and for the thresholds this
# enforces (covgate.toml for the diff gate, PROJECT_MIN_LINES below for the
# project-wide floor).
set -euo pipefail

# Project-wide floor. Set just below the measured baseline (~59.6% on main)
# to leave room for run-to-run noise, then ratcheted up as coverage grows;
# see the coverage-gates plan for the target and rationale.
PROJECT_MIN_LINES=58

cd "$(dirname "${BASH_SOURCE[0]}")/.."

check=0
base=main
while [[ $# -gt 0 ]]; do
  case "$1" in
    --check) check=1; shift ;;
    --base) base="$2"; shift 2 ;;
    *) echo "scripts/coverage.sh: unknown argument: $1" >&2; exit 2 ;;
  esac
done

if ! command -v cargo-llvm-cov >/dev/null 2>&1 && ! cargo llvm-cov --version >/dev/null 2>&1; then
  echo "error: cargo-llvm-cov is not installed. See docs/DEVELOPMENT.md." >&2
  exit 2
fi

mkdir -p target/coverage

echo "==> Running instrumented tests..."
cargo llvm-cov --no-report

echo
echo "==> Project-wide coverage"
set +e
cargo llvm-cov report --fail-under-lines "$PROJECT_MIN_LINES"
project_status=$?
set -e
if [[ $project_status -ne 0 ]]; then
  echo "Below the ${PROJECT_MIN_LINES}% project floor." >&2
fi

echo
echo "==> Diff coverage against $base"
cargo llvm-cov report --json --output-path target/coverage/coverage.json >/dev/null
diff_status=0
if command -v covgate >/dev/null 2>&1; then
  covgate check target/coverage/coverage.json --base "$base" || diff_status=$?
else
  echo "warning: covgate is not installed; skipping the diff gate. See docs/DEVELOPMENT.md." >&2
  diff_status=2
fi

if [[ $check -eq 1 ]]; then
  exit $(( project_status != 0 || diff_status != 0 ))
fi
