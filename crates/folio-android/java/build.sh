#!/bin/sh
# Compile the Java side of the keyboard bridge into src/classes.dex.
#
# The dex file is checked in, so building the crate takes no Java. Run this
# after a change to the Java source. It needs a JDK and the Android SDK
# with a platform and the build tools:
#
#   ANDROID_HOME=~/Android/Sdk crates/folio-android/java/build.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
sdk=${ANDROID_HOME:?set ANDROID_HOME to the Android SDK}
platform=$(ls -d "$sdk"/platforms/android-* | sort -V | tail -n 1)
tools=$(ls -d "$sdk"/build-tools/* | sort -V | tail -n 1)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

javac -source 8 -target 8 -Xlint:-options -classpath "$platform/android.jar" -d "$out/classes" \
    "$here"/dev/folio/input/*.java
"$tools/d8" --release --min-api 26 --lib "$platform/android.jar" --output "$out" \
    $(find "$out/classes" -name '*.class')
cp "$out/classes.dex" "$here/../src/classes.dex"
