#!/usr/bin/env bash
# Fuzz the parsers and cleaners. Seeds: every file in samples/.
#   scripts/fuzz.sh [seconds per target, default 300]
set -euo pipefail
cd "$(dirname "$0")/.."
SECS=${1:-300}
# libFuzzer needs a C++ compiler; fall back to clang++ if there is no c++.
command -v c++ >/dev/null || export CXX=${CXX:-$(command -v clang++)} CC=${CC:-$(command -v clang)}
JOBS=$(( $(nproc) / 2 ))
for t in analyze clean blur; do
  mkdir -p fuzz/corpus/$t
  if [ $t = blur ]; then
    # 16 bytes of area coordinates, then a small photo.
    for f in samples/jpeg/*.jpg samples/png/*.png; do
      { printf '\x10\x00\x10\x00\x40\x00\x40\x00\xf0\xff\x00\x00\x00\x10\x08\x00'; cat "$f"; } > fuzz/corpus/$t/$(basename "$f")
    done
  else
    cp samples/*/* fuzz/corpus/$t/ 2>/dev/null || true
  fi
  rm -f fuzz/corpus/$t/README.md
  cargo +nightly fuzz run $t fuzz/corpus/$t -- -max_total_time=$SECS -max_len=262144 \
    -timeout=10 -rss_limit_mb=2048 -jobs=$JOBS -workers=$JOBS -print_final_stats=1 2>&1 | tail -3
done
