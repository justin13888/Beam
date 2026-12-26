#!/bin/sh
# Everything Play's store listing needs in pictures, in one command: what
# `mise run android:play:assets` runs.
#
#   1. refuse to start unless the images could be pinned to a commit
#   2. install the emulator and build the server, if they are not there yet
#   3. drive the app through the listing's screens on the emulator, over a
#      real server holding Blender's open movies (scripts/android-e2e.sh --store)
#   4. check the captures against Play's rules and put them in
#      beam-android/fastlane/metadata/android/en-US/images/, with
#      play-assets.json naming the commit they were taken of (:app:playAssets)
#
# The images are committed after the commit they show, so the manifest names
# that one: it has to be clean and on origin/master, because pull requests here
# are squashed and a branch's own commits do not outlive the merge.
#
# BEAM_PLAY_ASSETS_PREVIEW=1 skips that and writes to
# beam-android/app/build/outputs/play-assets/ instead, for working on the
# captures themselves.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
metadata=beam-android/fastlane/metadata/android/en-US/images

refuse() {
    echo "android:play:assets: $1" >&2
    echo "android:play:assets: set BEAM_PLAY_ASSETS_PREVIEW=1 to take them anyway, outside the committed directory" >&2
    exit 1
}
commit=$(git rev-parse HEAD)
clean() {
    [ -z "$(git status --porcelain -- . ":(exclude)$metadata")" ] && [ "$(git rev-parse HEAD)" = "$commit" ]
}

if [ "${BEAM_PLAY_ASSETS_PREVIEW:-0}" = 1 ]; then
    images=app/build/outputs/play-assets
    clean || commit="$commit-dirty"
else
    images=${metadata#beam-android/}
    clean || refuse "the working tree has changes, so no commit is what the app would be built from"
    git fetch --quiet origin master || refuse "could not fetch origin/master to look for $commit"
    git merge-base --is-ancestor "$commit" origin/master || refuse "$commit is not on origin/master"
fi

mise run android:avd
# The emulator links X11 and PulseAudio even with no window and no sound, and a
# server or container host often has neither. Said here, by name, rather than
# as a device that never attaches some minutes from now.
if command -v ldd >/dev/null 2>&1; then
    emulator_dir="$ANDROID_SDK_ROOT/emulator"
    # ANGLE is opened at run time, so the emulator binary's own list omits it.
    missing=$(find "$emulator_dir/qemu" "$emulator_dir/lib64/gles_angle" \
        \( -name 'qemu-system-*-headless' -o -name 'libGLESv2.so' -o -name 'libEGL.so' \) -exec \
        env LD_LIBRARY_PATH="$emulator_dir/lib64:$emulator_dir/lib64/qt/lib:${LD_LIBRARY_PATH:-}" ldd {} + 2>/dev/null |
        awk '/not found/ { print $1 }' | sort -u | tr '\n' ' ')
    # Opened by name at run time too, so ldd cannot see it at all.
    case "$(ldconfig -p 2>/dev/null || true)" in
    *libX11-xcb.so.1*) ;;
    *)
        found=""
        old_ifs=$IFS
        IFS=:
        for dir in ${LD_LIBRARY_PATH:-}; do [ ! -e "$dir/libX11-xcb.so.1" ] || found=1; done
        IFS=$old_ifs
        [ -n "$found" ] || missing="${missing}libX11-xcb.so.1 "
        ;;
    esac
    [ -z "$missing" ] || {
        echo "android:play:assets: the emulator needs libraries this host does not have: $missing" >&2
        exit 1
    }
fi
mise run android:stack:server
rm -rf beam-android/app/build/outputs/play-captures
scripts/android-e2e.sh --store

# A run is long enough to edit a file or switch branches under.
[ "${BEAM_PLAY_ASSETS_PREVIEW:-0}" = 1 ] || clean || refuse "the working tree changed during the run"

cd beam-android
./gradlew --max-workers="${BEAM_GRADLE_WORKERS:-4}" -q :app:playAssets \
    "-PbeamPlayCommit=$commit" \
    "-PbeamPlayImages=$images" \
    "-PbeamPlaySystemImage=$(cat app/build/outputs/play-captures/system-image.txt)"
echo "android:play:assets: $commit is in beam-android/$images"
echo "android:play:assets: Play's API takes no foldable screenshots; upload foldableScreenshots/ in Play Console"
