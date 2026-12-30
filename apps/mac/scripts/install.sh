#!/bin/sh
# Builds Skipper and installs it for the signed-in user. The app contains the server, and
# keeps it running in the background. Run this again to replace it with a new build.
set -eu
cd "$(dirname "$0")/.."
app=/Applications/Skipper.app

if pgrep -xq Skipper; then
    echo "Skipper is open. Quit it, and run this again." >&2
    exit 1
fi

scripts/build-app.sh
rm -rf "$app"
ditto build/Skipper.app "$app"
# The app does this too, but here it is easier to see what goes wrong. Agents keep working.
"$app/Contents/MacOS/skipper-server" install
echo "Installed $app. The server's log is ~/Library/Logs/Skipper/server.log"
open "$app"
