#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gianluca Boiano
# SPDX-License-Identifier: GPL-3.0-only
#
# Checks what no emulator is there to check in CI: that a packaged APK has the pieces the app
# starts from.
#
#   crates/aulos/android/verify_apk.sh target/debug/apk/aulos.apk
#
# * the manifest launches dev.gpui.mobile.GpuiInputActivity and declares the media service;
# * classes.dex (the media service) and classes2.dex (the activity) are in it;
# * the activity's dex has the methods gpui_ce_mobile calls (gpuiShowKeyboard, ...), forwards
#   activity results, and has the Storage Access Framework helper the file dialogs use
#   (io.github.m0rf30.aulos.Storage, with the edit-in-place and audio-focus entry points);
# * the manifest opts out of Auto Backup (credentials are plain files in the app's data);
# * every native library exports what Java binds by name (nativeInsets, nativeIme) and what
#   android-activity starts from (ANativeActivity_onCreate), so an UnsatisfiedLinkError cannot
#   hide until the first keyboard.
# Needs ANDROID_HOME (or ANDROID_SDK_ROOT) with build-tools, and the NDK's llvm-nm (from
# ANDROID_NDK_ROOT, else the PATH).
set -euo pipefail

apk=${1:?usage: verify_apk.sh app.apk}
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?set ANDROID_HOME}}
# shellcheck disable=SC2012
tools="$sdk/build-tools/$(ls -1 "$sdk/build-tools" | LC_ALL=C sort -V | tail -1)"
nm=llvm-nm
if [ -n "${ANDROID_NDK_ROOT:-}" ]; then
  nm="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "verify_apk: $*" >&2; exit 1; }

manifest=$("$tools/aapt" dump xmltree "$apk" AndroidManifest.xml)
grep -q 'android:name(.*)="dev.gpui.mobile.GpuiInputActivity"' <<<"$manifest" ||
  fail "the manifest does not launch dev.gpui.mobile.GpuiInputActivity"
grep -q 'android:name(.*)="io.github.m0rf30.aulos.MediaService"' <<<"$manifest" ||
  fail "the manifest has no MediaService"
grep -q 'android:allowBackup(.*)=(type 0x12)0x0' <<<"$manifest" ||
  fail "the manifest does not set allowBackup=false"
lib_name=$(grep -A1 'android.app.lib_name' <<<"$manifest" | grep -o 'value(.*)="[^"]*"' | head -1 | sed 's/.*="\(.*\)"/\1/')
[ -n "$lib_name" ] || fail "the manifest has no android.app.lib_name"

listing=$(unzip -Z1 "$apk")
for dex in classes.dex classes2.dex; do
  grep -qx "$dex" <<<"$listing" || fail "$dex is not in the APK"
done
unzip -p "$apk" classes2.dex > "$work/classes2.dex"
dump=$("$tools/dexdump" "$work/classes2.dex")
for method in gpuiShowKeyboard gpuiHideKeyboard gpuiResetComposition gpuiUpdateInputSnapshot \
  nativeInsets nativeIme onActivityResult start redirectDir commitFile commitSave nativeResult \
  editPlan commitEdit; do
  grep -q "name *: '$method'" <<<"$dump" || fail "classes2.dex has no $method"
done
grep -q "Class descriptor *: 'Lio/github/m0rf30/aulos/Storage;'" <<<"$dump" ||
  fail "classes2.dex has no io.github.m0rf30.aulos.Storage"
grep -q "Class descriptor *: 'Lio/github/m0rf30/aulos/AudioFocus;'" <<<"$dump" ||
  fail "classes2.dex has no io.github.m0rf30.aulos.AudioFocus"

mapfile -t libs < <(grep -E '^lib/[^/]+/lib.*\.so$' <<<"$listing")
[ "${#libs[@]}" -gt 0 ] || fail "no native library in the APK"
for lib in "${libs[@]}"; do
  [ "$(basename "$lib")" = "lib$lib_name.so" ] || fail "$lib is not lib$lib_name.so (android.app.lib_name)"
  unzip -p "$apk" "$lib" > "$work/lib.so"
  exports=$("$nm" -D --defined-only "$work/lib.so")
  for symbol in ANativeActivity_onCreate Java_dev_gpui_mobile_GpuiInputActivity_nativeInsets \
    Java_dev_gpui_mobile_GpuiInputActivity_nativeIme; do
    grep -q " $symbol\$" <<<"$exports" || fail "$lib does not export $symbol"
  done
  echo "$lib: ok"
done
echo "verified $apk (library $lib_name)"
