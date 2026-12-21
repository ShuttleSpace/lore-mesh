#!/usr/bin/env bash
# Builds iOS device staticlib (aarch64-apple-ios) and simulator staticlib.
set -euo pipefail
cd "$(dirname "$0")/native"
SDK=$(xcrun --sdk iphoneos --show-sdk-path)
SIMSDK=$(xcrun --sdk iphonesimulator --show-sdk-path)
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export SDKROOT="$SDK"
export CARGO_TARGET_AARCH64_APPLE_IOS_LINKER="$(xcrun --sdk iphoneos -f clang)"
cargo build --target aarch64-apple-ios --release
export SDKROOT="$SIMSDK"
export CARGO_TARGET_AARCH64_APPLE_IOS_SIM_LINKER="$(xcrun --sdk iphonesimulator -f clang)"
cargo build --target aarch64-apple-ios-sim --release
