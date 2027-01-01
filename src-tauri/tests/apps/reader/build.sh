#!/bin/bash
# Makes the app. $1: a JDK, $2: an Android SDK with platform 34 and build tools 35.0.0, $3: the APK.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
jdk="$1/bin" tools="$2/build-tools/35.0.0" platform="$2/platforms/android-34/android.jar" apk="$3"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/classes" "$work/dex"
"$jdk/javac" -nowarn -Xlint:-options --release 17 -encoding UTF-8 -cp "$platform" -d "$work/classes" "$here"/*.java
"$jdk/java" -cp "$tools/lib/d8.jar" com.android.tools.r8.D8 --release --min-api 31 --lib "$platform" \
  --output "$work/dex" "$work"/classes/com/emufleet/reader/*.class
"$tools/aapt2" link -I "$platform" --manifest "$here/AndroidManifest.xml" -o "$work/app.apk"
(cd "$work/dex" && "$jdk/jar" --update --no-manifest --no-compress --file "$work/app.apk" classes.dex)
"$tools/zipalign" -f -p 4 "$work/app.apk" "$apk"
"$jdk/keytool" -genkeypair -keystore "$work/key" -storepass reader -alias reader -keyalg EC -validity 10000 \
  -dname CN=reader 2>/dev/null
"$jdk/java" -jar "$tools/lib/apksigner.jar" sign --v4-signing-enabled false --ks "$work/key" --ks-pass pass:reader "$apk"
