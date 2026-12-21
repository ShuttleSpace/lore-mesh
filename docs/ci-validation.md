# CI and Device Validation

- Repository: https://github.com/ShuttleSpace/lore-mesh
- Branch: `main`
- GitHub Actions workflow: `.github/workflows/mainline.yml` (`CI`)
- Passing matrix run: https://github.com/ShuttleSpace/lore-mesh/actions/runs/50729201786
- Matrix: `ubuntu-latest`, `macos-latest`, `windows-latest` with Python 3.12 and Rust 1.100.1
- Steps per OS: deterministic checks, workspace/contract tests, conformance + fault cleanup, agent loop + gate tests, work-package validation; security integration tests on Linux and macOS.

## Connected Android real device

- Device serial: `3acc2e3b`
- Fresh JNI instrumentation, SAF picker grant, force-stop persistence, and SAF revoke checks passed.
- Evidence: `docs/phase-3/evidence/P3-04-ANDROID/android-real-device-*.log`

## iOS Simulator

- Booted arm64 iPhone 17 simulator: `python3 tests/platform/ios/run_ios_tests.py` passed lifecycle/threading/cancel smoke.
- Evidence: `docs/phase-3/evidence/P3-03-IOS/ios-capability-report.json`, `ios-device-probe.log`

## Known remaining limits

- iOS physical-device E2E remains `NEEDS_USER_INPUT` (no connected physical device/signing profile).
- Android local VCS + sync + bundle end-to-end remains `BLOCKED`; the verified Android scope is JNI lifecycle/threading/cancel and SAF grant/revoke/persistence.
