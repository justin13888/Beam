# The Android half of run.sh, which sources this with the stack up: the debug
# app on the device adb has, or on an emulator booted for the run, played by
# beam-android/app/src/androidTest/.../NetworkBench.kt once for each case.

adb="$ANDROID_SDK_ROOT/platform-tools/adb"
if [ "$("$adb" get-state 2>/dev/null || true)" = device ]; then
    serial=$("$adb" get-serialno)
else
    serial=emulator-5580
    avd=${BEAM_ANDROID_E2E_AVD:-medium_phone}
    # As scripts/android-e2e.sh boots it, and for its reasons.
    "$ANDROID_SDK_ROOT/emulator/emulator" -avd "$avd" -port 5580 -no-window -no-audio \
        -no-boot-anim -no-snapshot -read-only -gpu "${BEAM_ANDROID_E2E_GPU:-guest}" \
        >"$work/emulator.log" 2>&1 &
    emulator_pid=$!
    booted=$serial
    tries=0
    until [ "$("$adb" -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do
        tries=$((tries + 1))
        [ "$tries" -lt 600 ] && kill -0 "$emulator_pid" 2>/dev/null || {
            tail -n 5 "$work/emulator.log" >&2
            echo "$0: the emulator did not boot" >&2
            exit 1
        }
        sleep 1
    done
fi
export ANDROID_SERIAL="$serial"
for setting in window_animation_scale transition_animation_scale animator_duration_scale; do
    "$adb" shell settings put global "$setting" 0
done
"$adb" uninstall dev.beam.android.debug >/dev/null 2>&1 || true
(cd beam-android && ./gradlew --max-workers="$BEAM_GRADLE_WORKERS" :app:installDebug :app:installDebugAndroidTest)

NETBENCH_ADB=$adb
NETBENCH_FINGERPRINT=$(openssl x509 -in "$work/tls/cert.pem" -noout -fingerprint -sha256 | sed 's/^.*=//; s/://g')
export NETBENCH_ADB NETBENCH_FINGERPRINT
node scripts/netbench/android.mjs
