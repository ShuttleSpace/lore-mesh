#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT"
ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
NDK="$ANDROID_HOME/ndk/27.0.12077973"
API=36
PLATFORM="$ANDROID_HOME/platforms/android-$API/android.jar"
TOOLS="$ANDROID_HOME/build-tools/36.0.0"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android28-clang"

(cd native && cargo build --release --target aarch64-linux-android)
mkdir -p app/build/classes app/build/dex app/build/apk
rm -rf app/build/classes/* app/build/dex/* app/build/apk/*
javac -source 17 -target 17 -cp "$PLATFORM" -d app/build/classes \
  app/src/com/loremesh/lospike/MainActivity.java
"$TOOLS/d8" --lib "$PLATFORM" --min-api 28 --output app/build/dex \
  $(find app/build/classes -name '*.class')
"$TOOLS/aapt2" link -o app/build/base.apk -I "$PLATFORM" --manifest app/AndroidManifest.xml
cp app/build/base.apk app/build/apk/lospike.apk
(cd app/build/apk && zip -q -j lospike.apk ../dex/classes.dex && \
  mkdir -p lib/arm64-v8a && \
  cp ../../../native/target/aarch64-linux-android/release/liblospike.so lib/arm64-v8a/ && \
  zip -q -r lospike.apk lib)
"$TOOLS/zipalign" -f 4 app/build/apk/lospike.apk app/build/aligned.apk
[ -f app/build/debug.keystore ] || keytool -genkeypair \
  -keystore app/build/debug.keystore -storepass android -keypass android \
  -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
  -dname 'CN=Android Debug,O=Android,C=US'
"$TOOLS/apksigner" sign --ks app/build/debug.keystore --ks-pass pass:android \
  --key-pass pass:android --ks-key-alias androiddebugkey \
  --out app/build/lospike-debug.apk app/build/aligned.apk
