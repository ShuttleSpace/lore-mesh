# Android mobile E2E provenance

- Upstream Lore commit: `8359fdf770ec19e21feff82b3f6698fad0129aeb` (same baseline as Phase -1).
- Android build fixes: `lore-android.patch` (two platform-gating changes: `lore-revision/build.rs` recognizes `android` as Linux SWFS/no-op; `lore-client` completions filename cfg includes `android`).
- Rust toolchain: `1.99.1`; target `aarch64-linux-android`; NDK `27.0.12077973` clang `aarch64-linux-android24-clang(++)` for Lore CLI and `aarch64-linux-android26-clang` for Lo FFI/JNI.

## Build commands

```sh
# Patched Lore CLI (run in a checkout at the pinned commit with lore-android.patch applied)
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android24-clang
export CC_aarch64_linux_android=$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android24-clang
export CXX_aarch64_linux_android=$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android24-clang++
export AR_aarch64_linux_android=$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin/llvm-ar
rustup run 1.99.1 cargo build --release --locked -p lore-client --bin lore --target aarch64-linux-android

# Lo CLI for Android (repo root, same NDK env)
rustup run 1.99.1 cargo build --release --locked -p lo-cli --bin lo --target aarch64-linux-android

# APK build embeds liblore_cli.so + liblo_cli.so in target/test APKs (not the AAR)
LO_ANDROID_MOBILE=1 LO_ANDROID_NO_EVIDENCE=1 \
  LO_LORE_BIN=/tmp/lore-upstream-android/target/aarch64-linux-android/release/lore \
  python3 platforms/android/build_android.py

# Host loreserver (fresh store) reachable from device LAN; e.g. default bind 0.0.0.0:41337/41339
/tmp/lore-target/release/loreserver >/tmp/loreserver.log 2>&1 &

# Real-device run (installs APKs, runs jni/grant/verify/mobile instrumentation phases)
python3 tests/platform/android/run_android_e2e.py --device 3acc2e3b --remote lore://192.168.8.102:41337
```

## Device result

- Device: Redmi K30 Pro Zoom Edition, Android 12, aarch64 (`3acc2e3b`).
- Instrumentation runs inside the app sandbox and executes bundled `liblo_cli.so` / `liblore_cli.so` from the app native library dir.
- PASS: JNI lifecycle; SAF picker grant persistence and revocation; bundle export/verify/import; Lo CLI init/stage/commit/push/clone/second commit/push/sync against host `loreserver` over LAN.
- Evidence: `android-real-device-*.log`, `android-device-e2e-summary.json`, `android-mobile-traceability.json`.
- APKs are ~95 MB because the patched `lore` CLI (~89 MB unstripped) is embedded; APKs are not copied into git evidence.
