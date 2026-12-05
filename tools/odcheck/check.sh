#!/bin/sh
# pnpm check:odcheck: the independent checker (tools/odcheck, D640) against every sample, then its own tests.
# Skipped with a note when python3 is not installed: nothing else in the repository needs Python.
if ! command -v python3 >/dev/null 2>&1; then
  echo "odcheck: python3 not found, skipped (tools/odcheck needs only Python 3's standard library)"
  exit 0
fi
cd "$(dirname "$0")/../.." || exit 1
python3 -I -B tools/odcheck/odcheck.py --samples -q || exit 1
python3 -I -B tools/odcheck/test_odcheck.py
