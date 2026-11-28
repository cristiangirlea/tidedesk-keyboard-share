#!/bin/sh
set -eu
export JDK_JAVA_OPTIONS="${JDK_JAVA_OPTIONS:-} -Djdk.lang.processReaperUseDefaultStackSize=true"
cd "$(dirname "$0")"
mkdir -p build/unix/classes build/unix/tests build/unix/jars dist
javac --release 21 -encoding UTF-8 -d build/unix/classes src/*.java
cp src/portal.py assets/tidedesk-256.png build/unix/classes/
jar --create --file build/unix/jars/keyboard-share.jar --main-class KeyboardShare -C build/unix/classes .
javac --release 21 -cp build/unix/classes -d build/unix/tests tests/LinkTest.java
java -Djava.awt.headless=true -cp build/unix/classes:build/unix/tests LinkTest
stage=$(mktemp -d)
name='TideDesk Keyboard Share'
jpackage -J-Djdk.lang.processReaperUseDefaultStackSize=true --type app-image --dest "$stage" --name "$name" --input build/unix/jars --main-jar keyboard-share.jar --app-version 0.1.0 --vendor TideDesk --java-options '-Djdk.lang.processReaperUseDefaultStackSize=true' --add-modules java.desktop,jdk.crypto.ec --jlink-options '--strip-debug --no-man-pages --no-header-files'
case "$(uname -s)" in
 Darwin) ditto -c -k --keepParent "$stage/$name.app" "dist/TideDesk-Keyboard-Share-macOS-$(uname -m)-preview.zip" ;;
 Linux) tar czf "dist/TideDesk-Keyboard-Share-Linux-$(uname -m)-preview.tar.gz" -C "$stage" "$name" ;;
esac
