#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
SDK="$(xcrun --sdk iphonesimulator --show-sdk-path)"
APP="$ROOT/helper-app/build/SpikeFiles.app"
mkdir -p "$APP"
clang -target arm64-apple-ios17.0-simulator -isysroot "$SDK" -framework UIKit -framework Foundation \
  -o "$APP/SpikeFiles" "$ROOT/helper-app/main.m"
cp "$ROOT/helper-app/Info.plist" "$APP/Info.plist"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
