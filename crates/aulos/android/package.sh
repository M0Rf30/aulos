#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gianluca Boiano
# SPDX-License-Identifier: GPL-3.0-only
#
# Adds the Java side to the APK that `cargo apk build` just produced, then aligns it and signs it
# again (debug) or leaves it unsigned for sign.sh (release): classes.dex (the media service, see
# build_dex.py), classes2.dex (the activity, the storage and audio-focus helpers, compiled from
# java/ with javac and d8) and their manifest entries.
#
#   cargo apk build [--release] -p aulos --lib
#   crates/aulos/android/package.sh debug|release
#   crates/aulos/android/sign.sh target/release/apk/aulos.apk dist/aulos-<version>-android.apk
#
# Why: cargo-apk's manifest model has no <service>/<receiver> and cannot add a
# classes.dex. It leaves the generated AndroidManifest.xml and the lib/<abi>
# tree in target/<profile>/apk, so this script repeats cargo-apk's own last
# steps (aapt package, aapt add, zipalign, apksigner) on those files with the
# <service> inserted, the activity renamed, auto backup turned off and the dex files added. The
# output replaces target/<profile>/apk/aulos.apk:
#   debug:   signed with ~/.android/debug.keystore (password "android"), made by cargo-apk;
#   release: aligned and unsigned. cargo-apk insists on some key for a release build: give it a
#            throwaway one (CARGO_APK_RELEASE_KEYSTORE of a freshly generated keystore); the
#            real key only meets the finished APK, in sign.sh.
# Needs ANDROID_HOME (or ANDROID_SDK_ROOT) with build-tools and platform 34, and a JDK (javac)
# next to the java that d8 runs on.
set -euo pipefail

profile=${1:?usage: package.sh debug|release}
case "$profile" in
  debug | release) ;;
  *) echo "profile must be debug or release" >&2; exit 2 ;;
esac

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
dir=${CARGO_TARGET_DIR:-$root/target}/$profile/apk
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?set ANDROID_HOME}}
apk_name=aulos
target_sdk=34

# cargo-apk uses the greatest build-tools directory name.
# shellcheck disable=SC2012
tools="$sdk/build-tools/$(ls -1 "$sdk/build-tools" | LC_ALL=C sort -V | tail -1)"
android_jar="$sdk/platforms/android-$target_sdk/android.jar"

[ -f "$dir/AndroidManifest.xml" ] || {
  echo "no $dir/AndroidManifest.xml: run cargo apk build first" >&2
  exit 1
}
[ -f "$here/classes.dex" ] || { echo "missing $here/classes.dex" >&2; exit 1; }

cd "$dir"
cp "$here/classes.dex" classes.dex

# The activity: gpui_ce_mobile needs a NativeActivity subclass with the Java half of its text
# input and insets (java/dev/gpui/mobile/GpuiInputActivity.java). It goes into a second dex.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mapfile -t sources < <(find "$here/java" -name '*.java' | LC_ALL=C sort)
javac --release 8 -Xlint:-options -classpath "$android_jar" -d "$work/classes" "${sources[@]}"
mapfile -t classes < <(find "$work/classes" -name '*.class' | LC_ALL=C sort)
"$tools/d8" --release --min-api 26 --lib "$android_jar" --output "$work" "${classes[@]}"
cp "$work/classes.dex" classes2.dex

# cargo-apk declares a plain NativeActivity.
activity='dev.gpui.mobile.GpuiInputActivity'
if ! grep -q "android:name=\"$activity\"" AndroidManifest.xml; then
  grep -q 'android:name="android.app.NativeActivity"' AndroidManifest.xml
  sed -i "s#android:name=\"android.app.NativeActivity\"#android:name=\"$activity\"#" AndroidManifest.xml
fi

# Server passwords are plain files in the app's private directory (Android has no keyring this
# app can use): keep them, the library database and the settings out of Auto Backup and
# `adb backup`. cargo-apk's manifest model has no key for the attribute.
if ! grep -q 'android:allowBackup=' AndroidManifest.xml; then
  grep -q '<application ' AndroidManifest.xml
  sed -i 's#<application #<application android:allowBackup="false" #' AndroidManifest.xml
fi

# The foreground service. `foregroundServiceType` is mandatory on Android 14
# (target 34) and what the dex's `startForeground(id, notification)` relies on.
service='<service android:name="io.github.m0rf30.aulos.MediaService" android:exported="false" android:foregroundServiceType="mediaPlayback"/>'
if ! grep -q 'io.github.m0rf30.aulos.MediaService' AndroidManifest.xml; then
  grep -q '</application>' AndroidManifest.xml
  # `&` in a sed replacement would be special; the service string has none.
  sed -i "s#</application>#${service}</application>#" AndroidManifest.xml
fi

# cargo-apk stores the debug build uncompressed.
compression=()
if [ "$profile" = debug ]; then
  compression=(-0 "")
fi

unaligned="$apk_name-unaligned.apk"
rm -f "$unaligned"
"$tools/aapt" package -f -F "$unaligned" -M AndroidManifest.xml -I "$android_jar" \
  -S "$root/crates/aulos/android/res" -A "$root/crates/aulos-core/assets" \
  ${compression[@]+"${compression[@]}"}
# Every lib/<abi>/*.so cargo-apk copied, plus the dex.
mapfile -t files < <(find lib -type f -name '*.so' | LC_ALL=C sort)
"$tools/aapt" add ${compression[@]+"${compression[@]}"} "$unaligned" "${files[@]}" classes.dex classes2.dex
"$tools/zipalign" -f -v 4 "$unaligned" "$apk_name.apk" > /dev/null

if [ "$profile" = debug ]; then
  APK_KEYSTORE_PASSWORD=android "$tools/apksigner" sign --ks "${HOME}/.android/debug.keystore" \
    --ks-pass env:APK_KEYSTORE_PASSWORD "$apk_name.apk"
  "$tools/apksigner" verify "$apk_name.apk"
  echo "packaged and signed $dir/$apk_name.apk (debug key)"
else
  # A release APK leaves here aligned but unsigned: the key must not be anywhere near the build
  # (every build script and proc macro of the dependency tree ran in it). sign.sh signs it.
  echo "packaged $dir/$apk_name.apk (unsigned: run sign.sh)"
fi
