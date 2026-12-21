#!/usr/bin/env bash
# Non-interactive Android real-device host probe tests. SAF picker flow is run separately.
set -euo pipefail
SERIAL="${1:?usage: $0 <adb-serial>}"
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT="$ROOT/docs/phase-minus-1/host-spikes/raw-logs"
PKG=com.loremesh.lospike
ACT="$PKG/.MainActivity"
mkdir -p "$OUT"
adb -s "$SERIAL" logcat -c
adb -s "$SERIAL" shell pm clear "$PKG"
sleep 1
adb -s "$SERIAL" logcat -c
adb -s "$SERIAL" shell am start -W -n "$ACT" --es mode normal >/dev/null
sleep 2
adb -s "$SERIAL" logcat -d -s LoSpike:I | tr -d '\r' > "$OUT/android-device-normal-fresh.log"
adb -s "$SERIAL" shell am force-stop "$PKG"
adb -s "$SERIAL" logcat -c
adb -s "$SERIAL" shell am start -W -n "$ACT" --es mode normal >/dev/null
sleep 2
adb -s "$SERIAL" logcat -d -s LoSpike:I | tr -d '\r' > "$OUT/android-device-keystore-reopen.log"
adb -s "$SERIAL" shell am force-stop "$PKG"
adb -s "$SERIAL" logcat -c
adb -s "$SERIAL" shell am start -n "$ACT" --es mode kill >/dev/null
sleep 2
adb -s "$SERIAL" logcat -d -s LoSpike:I | tr -d '\r' > "$OUT/android-device-kill-stage.log"
if adb -s "$SERIAL" shell pidof "$PKG" >/dev/null 2>&1; then
  echo "ERROR: process still alive after kill" >&2; exit 1
fi
echo "process_after_kill=absent" >> "$OUT/android-device-kill-stage.log"
adb -s "$SERIAL" logcat -c
adb -s "$SERIAL" shell am start -W -n "$ACT" --es mode recover >/dev/null
sleep 2
adb -s "$SERIAL" logcat -d -s LoSpike:I | tr -d '\r' > "$OUT/android-device-recover.log"
cat "$OUT"/android-device-*.log
