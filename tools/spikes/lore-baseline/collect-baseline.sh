#!/usr/bin/env bash
# P-1-01 reproducible baseline collector. Writes raw environment + upstream probe
# output under docs/phase-minus-1/lore-baseline/raw. Usage: collect-baseline.sh <lore-checkout> <out-dir>
set -euo pipefail
LORE="${1:?lore checkout path}"
OUT="${2:?output directory}"
mkdir -p "$OUT/raw"
{
  echo "collected_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "lore_path=$LORE"
  echo "remote=$(git -C "$LORE" remote get-url origin)"
  echo "commit=$(git -C "$LORE" rev-parse HEAD)"
  echo "branch=$(git -C "$LORE" branch --show-current)"
  echo "dirty=$(git -C "$LORE" status --porcelain | wc -l | tr -d ' ')"
  echo "submodules=$(git -C "$LORE" submodule status | wc -l | tr -d ' ')"
} > "$OUT/lore-commit.txt"
git -C "$LORE" status --porcelain=v2 --branch > "$OUT/raw/git-status.txt"
git -C "$LORE" submodule status > "$OUT/raw/git-submodules.txt"
git -C "$LORE" log -1 --format='%H %cI %s' > "$OUT/raw/git-head.txt"
{
  echo '$ rustc --version -v'; rustc --version -v
  echo '$ cargo --version'; cargo --version
  echo '$ rustup show'; rustup show
  echo '$ rustup target list --installed'; rustup target list --installed
  echo '$ clang --version'; clang --version
  echo '$ cc --version'; cc --version
  echo '$ cmake --version'; cmake --version
  echo '$ ninja --version'; ninja --version
  echo '$ python3 --version'; python3 --version
  echo '$ node --version'; node --version
  echo '$ java -version'; java -version 2>&1
  echo '$ uname -a'; uname -a
  echo '$ sw_vers'; sw_vers 2>/dev/null || true
  echo '$ xcodebuild -version'; xcodebuild -version 2>/dev/null || true
  echo '$ xcrun --sdk iphoneos --show-sdk-version'; xcrun --sdk iphoneos --show-sdk-version 2>/dev/null || true
  echo '$ xcrun --sdk iphonesimulator --show-sdk-version'; xcrun --sdk iphonesimulator --show-sdk-version 2>/dev/null || true
  echo '$ gradle --version'; gradle --version 2>/dev/null | head -8 || true
  echo "ANDROID_HOME=${ANDROID_HOME:-}"; echo "ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-}"
  echo '$ adb devices -l'; adb devices -l 2>/dev/null || true
  echo '$ security find-identity -v -p codesigning'; security find-identity -v -p codesigning 2>/dev/null || true
  echo '$ xctrace list devices'; xcrun xctrace list devices 2>/dev/null | head -20 || true
} > "$OUT/raw/toolchain-raw.txt" 2>&1
echo "baseline collected in $OUT"
