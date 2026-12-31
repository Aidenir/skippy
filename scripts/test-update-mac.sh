#!/bin/sh
# Updates an installed app, from a release on this Mac with throwaway keys. It changes
# the Mac it runs on, so it only runs on GitHub.
set -eu
cd "$(dirname "$0")/.."
: "${CI:?this is only for a machine that is thrown away afterwards}"

installed=/Applications/Skipper.app
id=io.github.aidenir.skipper
port=8123

version_of() {
    plutil -extract CFBundleShortVersionString raw "$1/Contents/Info.plist"
}

quit() {
    osascript -e "quit app \"$installed\"" || true
    for _ in $(seq 20); do
        pgrep -x Skipper >/dev/null || return 0
        sleep 0.5
    done
    echo "The app did not quit" >&2
    exit 1
}

# Opens and quits the app until it is `$1`, or gives up after `$2` times. A download
# that is ready is installed when the app quits.
update_app() {
    for _ in $(seq "$2"); do
        defaults delete $id SULastCheckTime 2>/dev/null || true
        open "$installed"
        sleep 15
        quit
        sleep 5
        [ "$(version_of $installed)" != "$1" ] || return 0
    done
    return 1
}

# What the test runs while an agent is working.
if [ "${1-}" = update ]; then
    if ! update_app 0.9.2 6; then
        echo "The app was not updated" >&2
        log show --last 5m --style compact \
            --predicate 'process == "Skipper" OR process == "Autoupdate"' | tail -100 >&2
        exit 1
    fi
    # The new app brings the new server, a moment after it opens.
    open "$installed"
    for _ in $(seq 60); do
        case $(readlink ~/.skipper/current) in
        versions/0.9.2+*) [ -e ~/.skipper/switch.json ] || exit 0 ;;
        esac
        sleep 1
    done
    echo "The server was not updated" >&2
    exit 1
fi

work=$(mktemp -d)
release/make-keys.sh "$work/keys"
cp "$work/keys/public-key.txt" release/public-key.txt
UPDATE_KEY=$(cat "$work/keys/update-key.txt")
CERTIFICATE=$(base64 -i "$work/keys/certificate.p12")
CERTIFICATE_PASSWORD=$(cat "$work/keys/certificate-password.txt")
RELEASES=http://localhost:$port
# Release builds of three versions took a quarter of an hour.
export CONFIGURATION=debug
export UPDATE_KEY CERTIFICATE CERTIFICATE_PASSWORD RELEASES
mkdir "$work/servers"
echo 'a server for Linux' >"$work/servers/skipper-server-x86_64-unknown-linux-gnu"
echo '- Something **new**' >"$work/notes.md"

# Makes version $1, and a release of it in $2.
make_release() {
    sed -i '' "s/^version = .*/version = \"$1\"/" Cargo.toml
    cargo update --workspace --offline
    apps/mac/scripts/build-app.sh
    app=$work/$1/Skipper.app
    mkdir "$work/$1"
    ditto apps/mac/build/Skipper.app "$app"
    plist=$app/Contents/Info.plist
    plutil -replace SUFeedURL -string "$RELEASES/latest/appcast.xml" "$plist"
    plutil -insert NSAppTransportSecurity -json '{"NSAllowsLocalNetworking": true}' "$plist"
    SIGN_UPDATE=$(find "$PWD/apps/mac/.build/artifacts" -name sign_update -not -path '*old*' | head -1)
    export SIGN_UPDATE
    release/package.sh "$app" "$work/servers" "$2/download/v$1" "$work/notes.md"
}
releases=$work/releases
cargo fetch --locked
make_release 0.9.1 "$releases"
make_release 0.9.2 "$releases"
make_release 0.9.3 "$releases"
codesign --display --requirements - "$work/0.9.2/Skipper.app/Contents/MacOS/skipper-server"
cargo build --bin skipper-fake-agent
cargo test --test installed --no-run
cp target/debug/skipper-fake-agent "$work/"

python3 -m http.server $port --bind localhost --directory "$releases" &
trap 'kill $!' EXIT
ln -s download/v0.9.2 "$releases/latest"

# The first install.
ditto "$work/0.9.1/Skipper.app" "$installed"
"$installed/Contents/MacOS/skipper-server" install -- \
    --name "Test server" --fake-agent "$work/skipper-fake-agent"
defaults write $id SUAutomaticallyUpdate -bool YES
open "$installed"
sleep 10
~/.skipper/current/skipper-server devices | grep . || {
    echo "The app did not pair with its own server" >&2
    exit 1
}
quit

export SKIPPER_UPDATE_TO=0.9.2
export SKIPPER_UPDATE_COMMAND="$PWD/scripts/test-update-mac.sh update"
cargo test --test installed -- --ignored
quit

# Adds one to the byte at $1 of the next version. Always changes it, unlike writing a
# fixed one, which can be there already.
archive=$releases/download/v0.9.3/Skipper-0.9.3.zip
cp "$archive" "$work/signed.zip"
change_byte() {
    python3 -c '
import sys
path, place = sys.argv[1], int(sys.argv[2])
data = bytearray(open(path, "rb").read())
data[place] = (data[place] + 1) % 256
open(path, "wb").write(data)' "$archive" "$1"
    if cmp "$work/signed.zip" "$archive"; then
        echo "The download was not changed" >&2
        exit 1
    fi
}
refuse_change() {
    change_byte "$1"
    started=$(date '+%Y-%m-%d %H:%M:%S')
    if update_app 0.9.3 1; then
        echo "The app installed a download that was changed at $1" >&2
        exit 1
    fi
    [ "$(version_of $installed)" = 0.9.2 ]
    # For the right reason, and not because the download failed.
    log show --start "$started" --info --style compact \
        --predicate 'process == "Skipper" OR process == "Autoupdate"' >"$work/log"
    if ! grep -m 1 "EdDSA signature does not match" "$work/log"; then
        echo "The app did not say why it refused the change at $1" >&2
        tail -100 "$work/log" >&2
        exit 1
    fi
    cp "$work/signed.zip" "$archive"
}
ln -sfh download/v0.9.3 "$releases/latest"
# In the middle of a file, and in the date of the first one. With the second, the app
# inside is still complete, and its own signature is right.
refuse_change 100000
refuse_change 10
# The same download without a change is fine, so the byte was all that was wrong.
if ! update_app 0.9.3 2; then
    echo "The app did not install the download that was not changed" >&2
    exit 1
fi
echo "The update worked, and changed downloads were refused"
