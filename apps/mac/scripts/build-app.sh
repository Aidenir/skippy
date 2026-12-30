#!/bin/sh
# Builds build/Skipper.app for this Mac.
set -eu
cd "$(dirname "$0")/.."

swift build --configuration release --product Skipper
app=build/Skipper.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$(swift build --configuration release --show-bin-path)/Skipper" "$app/Contents/MacOS/"
cp Info.plist "$app/Contents/"
# An ad-hoc signature is free, and Apple silicon does not run apps without one.
codesign --force --sign - "$app"
echo "Built $PWD/$app"
