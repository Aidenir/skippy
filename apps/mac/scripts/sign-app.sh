#!/bin/sh
# Signs an app and everything in it: sign-app.sh APP IDENTITY
#
# "-" as the identity makes an ad-hoc signature.
set -eu
app=$1
identity=$2

sign() {
    codesign --force --timestamp=none --sign "$identity" "$@"
}

# From the inside out, because each signature covers the ones within.
sparkle=$app/Contents/Frameworks/Sparkle.framework
sign "$sparkle/Versions/B/Autoupdate"
sign "$sparkle/Versions/B/Updater.app"
sign "$sparkle"
# macOS remembers what a program may do by this name and the certificate.
sign --identifier io.github.aidenir.skipper.server "$app/Contents/MacOS/skipper-server"
sign "$app"
codesign --verify --deep --strict "$app"
