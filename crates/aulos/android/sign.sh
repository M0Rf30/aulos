#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Gianluca Boiano
# SPDX-License-Identifier: GPL-3.0-only
#
# Signs an aligned, unsigned APK (the output of `package.sh release`) with the release key and
# verifies the result. This is the only step that sees the key: nothing is compiled here.
#
#   ANDROID_KEYSTORE=/path/to/release.keystore ANDROID_KEYSTORE_PASSWORD=... \
#     crates/aulos/android/sign.sh target/release/apk/aulos.apk dist/aulos-1.2.3-android.apk
#
# Needs ANDROID_HOME (or ANDROID_SDK_ROOT) with build-tools. The input is left alone.
set -euo pipefail

input=${1:?usage: sign.sh unsigned.apk signed.apk}
output=${2:?usage: sign.sh unsigned.apk signed.apk}
: "${ANDROID_KEYSTORE:?ANDROID_KEYSTORE is not set}"
: "${ANDROID_KEYSTORE_PASSWORD:?ANDROID_KEYSTORE_PASSWORD is not set}"
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?set ANDROID_HOME}}
# shellcheck disable=SC2012
tools="$sdk/build-tools/$(ls -1 "$sdk/build-tools" | LC_ALL=C sort -V | tail -1)"

mkdir -p "$(dirname "$output")"
"$tools/apksigner" sign --ks "$ANDROID_KEYSTORE" --ks-pass env:ANDROID_KEYSTORE_PASSWORD \
  --out "$output" "$input"
"$tools/apksigner" verify --print-certs "$output"
echo "signed $output"
