#!/bin/sh
# Installs Skipper's server on Linux and keeps it running, also while nobody is signed
# in. Run it as the user whose projects the agents work on:
#
#   curl -fsSL https://github.com/Aidenir/skippy/releases/latest/download/install-linux.sh | sh
#
# Add options for the server after `sh -s --`. Without --listen, a new server listens on
# this machine and on its Tailscale address, if there is one.
set -eu
umask 077

# Everything is in a function, so that half a download does nothing.
main() {
    releases=${SKIPPER_RELEASES:-https://github.com/Aidenir/skippy/releases/latest/download}
    # package.sh puts the key here.
    public_key='@PUBLIC_KEY@'
    installed=$HOME/.skipper/current/skipper-server

    case $(uname -s)-$(uname -m) in
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Linux-aarch64) target=aarch64-unknown-linux-gnu ;;
        *) fail "Skipper has no server for this kind of machine: $(uname -sm)" ;;
    esac
    for tool in curl openssl sha256sum systemctl loginctl; do
        command -v "$tool" >/dev/null || fail "This needs $tool, which is not installed."
    done

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    download server.json
    download server.json.sig
    # The first part says what kind of key it is.
    printf -- '-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEA%s\n-----END PUBLIC KEY-----\n' \
        "$public_key" >"$work/key.pem"
    openssl base64 -d -A -in "$work/server.json.sig" -out "$work/signature"
    openssl pkeyutl -verify -rawin -pubin -inkey "$work/key.pem" \
        -in "$work/server.json" -sigfile "$work/signature" >/dev/null 2>&1 ||
        fail "The release was not signed by Skipper, so it was not used."
    hash=$(sed -n "s/.*\"$target\": {.*\"sha256\": \"\([0-9a-f]*\)\".*/\1/p" "$work/server.json")
    [ -n "$hash" ] || fail "The release has no server for $target."
    download "skipper-server-$target"
    echo "$hash  $work/skipper-server-$target" | sha256sum --check --status ||
        fail "The download is not what Skipper released, so it was not used."
    chmod 700 "$work/skipper-server-$target"

    # Without this, Linux stops everything of a user who signs out.
    user=$(id -un)
    if [ "$(loginctl show-user "$user" --property Linger --value 2>/dev/null)" != yes ]; then
        echo "Allowing the server to run while you are signed out. This can ask for your password."
        sudo loginctl enable-linger "$user" || fail "Run this first: loginctl enable-linger $user"
    fi
    export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
    tries=0
    until systemctl --user show-environment >/dev/null 2>&1; do
        tries=$((tries + 1))
        [ "$tries" -lt 20 ] || fail "systemd does not run services for $user on this machine."
        sleep 0.5
    done

    # An installed server keeps the options it has.
    if [ ! -e "$HOME/.skipper/service.json" ] && ! has_listen "$@"; then
        tailscale=$(tailscale ip -4 2>/dev/null | head -n 1) || true
        if [ -n "$tailscale" ]; then
            # The first one is the address in pairing links.
            set -- --listen "$tailscale:7420" --listen 127.0.0.1:7420 "$@"
        else
            echo "Tailscale is not connected, so only this machine can reach the server."
        fi
    fi
    if [ $# -gt 0 ]; then
        "$work/skipper-server-$target" install -- "$@"
    else
        "$work/skipper-server-$target" install
    fi

    if [ -z "$("$installed" devices)" ]; then
        echo
        echo "Open this link on your Mac within five minutes to connect Skipper to this server:"
        "$installed" pair
    fi
}

fail() {
    echo "$1" >&2
    exit 1
}

download() {
    curl -fsSL --retry 3 -o "$work/$1" "$releases/$1" || fail "Could not download $releases/$1"
}

has_listen() {
    for option in "$@"; do
        case $option in --listen | --listen=*) return 0 ;; esac
    done
    return 1
}

main "$@"
