#!/usr/bin/env bash
# Fuzz the parsers and cleaners. Seeds: every file in samples/.
#   scripts/fuzz.sh [seconds per target, default 300]
set -euo pipefail
cd "$(dirname "$0")/.."
SECS=${1:-300}
# libFuzzer needs a C++ compiler; fall back to clang++ if there is no c++.
command -v c++ >/dev/null || export CXX=${CXX:-$(command -v clang++)} CC=${CC:-$(command -v clang)}
JOBS=$(( $(nproc) / 2 ))
for t in analyze clean; do
  mkdir -p fuzz/corpus/$t
  cp samples/*/* fuzz/corpus/$t/ 2>/dev/null || true
  rm -f fuzz/corpus/$t/README.md
  cargo +nightly fuzz run $t fuzz/corpus/$t -- -max_total_time=$SECS -max_len=262144 \
    -timeout=10 -rss_limit_mb=2048 -jobs=$JOBS -workers=$JOBS -print_final_stats=1 2>&1 | tail -3
done
