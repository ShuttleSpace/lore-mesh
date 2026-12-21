#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"
./build-native.sh
SDK="$(xcrun --sdk iphonesimulator --show-sdk-path)"
APP="$ROOT/app/build/LoSpikeIOS.app"
mkdir -p "$APP"
clang -target arm64-apple-ios17.0-simulator -isysroot "$SDK" \
  -framework UIKit -framework Foundation -framework Security \
  -Wl,-sectcreate,__TEXT,__entitlements,app/entitlements.plist \
  -o "$APP/LoSpikeIOS" app/main.m \
  native/target/aarch64-apple-ios-sim/release/liblospike_ios.a
cp app/Info.plist "$APP/Info.plist"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
