#!/bin/sh
# Takes pictures of the example server in build/Skipper.app, for looking at in a pull request.
set -eu
cd "$(dirname "$0")/.."
mkdir -p build/screenshots

shoot() {
    name=$1
    shift
    build/Skipper.app/Contents/MacOS/Skipper "$@" &
    app=$!
    sleep 6
    screencapture -x "build/screenshots/$name.png" || true
    if ! kill "$app"; then
        echo "The app quit by itself while showing $name" >&2
        exit 1
    fi
    wait "$app" || true
}

shoot chat --example
shoot terminal --example --run newTerminal
shoot tasks --example --run toggleTasks
shoot needs-you --example --run showNeedsYou
shoot new-project --example --run newProject
shoot connections --example --run connections
shoot pairing --example --pairing
