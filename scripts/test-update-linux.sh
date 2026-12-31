#!/bin/sh
# Updates a server that systemd runs, from a release on this machine with a throwaway
# key. It changes the machine it runs on, so it only runs on GitHub.
set -eu
cd "$(dirname "$0")/.."
: "${CI:?this is only for a machine that is thrown away afterwards}"
work=$(mktemp -d)
target=$(rustc -vV | sed -n 's/^host: //p')

openssl genpkey -algorithm ed25519 -out "$work/key.pem"
# The last 32 bytes are the key itself.
openssl pkey -in "$work/key.pem" -pubout -outform DER | tail -c 32 | base64 >release/public-key.txt

build() {
    sed -i "s/^version = .*/version = \"$1\"/" Cargo.toml
    cargo update --workspace --offline
    cargo build
    mkdir "$work/$1"
    cp target/debug/skipper-server "$work/$1/skipper-server-$target"
}
cargo fetch --locked
build 0.9.1
build 0.9.2
cargo test --test installed --no-run
fake_agent=$work/skipper-fake-agent
cp target/debug/skipper-fake-agent "$fake_agent"

release=$work/0.9.2
hash=$(sha256sum "$release/skipper-server-$target" | cut -d ' ' -f 1)
echo "{\"version\": \"0.9.2\", \"programs\": {\"$target\":
    {\"file\": \"skipper-server-$target\", \"sha256\": \"$hash\"}}}" >"$release/server.json"
openssl pkeyutl -sign -rawin -inkey "$work/key.pem" -in "$release/server.json" |
    base64 -w 0 >"$release/server.json.sig"
python3 -m http.server 8123 --bind 127.0.0.1 --directory "$release" >/dev/null 2>&1 &
trap 'kill $!' EXIT

"$work/0.9.1/skipper-server-$target" install -- \
    --name "Test server" --fake-agent "$fake_agent" --releases http://127.0.0.1:8123
# Options that do not work are refused, and the update below still uses the good ones.
if ~/.skipper/current/skipper-server install -- --listen 0.0.0.0:7420; then
    echo "The server took an address on every network" >&2
    exit 1
fi
export SKIPPER_UPDATE_TO=0.9.2
cargo test --test installed -- --ignored
~/.skipper/current/skipper-server update --from http://127.0.0.1:8123 | grep "nothing newer than 0.9.2"
systemctl --user --no-pager status skipper.service
~/.skipper/current/skipper-server uninstall
if systemctl --user is-active skipper.service; then
    echo "The server is still there after uninstalling it" >&2
    exit 1
fi
