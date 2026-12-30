#!/bin/sh
# Installs a release with the public install script on a clean Linux machine, which is a
# container with its own systemd. Then pairs over the network and restarts the machine.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
target=$(rustc -vV | sed -n 's/^host: //p')

# A release, signed with a throwaway key.
cargo build --package skipper-server --bin skipper-server
cargo test --test elsewhere --no-run
mkdir "$work/release"
cp target/debug/skipper-server "$work/release/skipper-server-$target"
openssl genpkey -algorithm ed25519 -out "$work/key.pem"
key=$(openssl pkey -in "$work/key.pem" -pubout -outform DER | tail -c 32 | base64)
sed "s|@PUBLIC_KEY@|$key|" release/install-linux.sh >"$work/release/install-linux.sh"
hash=$(sha256sum "$work/release/skipper-server-$target" | cut -d ' ' -f 1)
# The same form as in release/package.sh.
printf '{\n  "version": "%s",\n  "programs": {\n    "%s": {"file": "%s", "sha256": "%s"}\n  }\n}\n' \
    9.9.9 "$target" "skipper-server-$target" "$hash" >"$work/release/server.json"
openssl pkeyutl -sign -rawin -inkey "$work/key.pem" -in "$work/release/server.json" |
    base64 -w 0 >"$work/release/server.json.sig"

# The machine, with a user who can become root, like on a usual server.
docker build --quiet --tag skipper-machine - <<'DOCKER'
FROM ubuntu:24.04
RUN apt-get update -q && apt-get install -qy --no-install-recommends \
    systemd systemd-sysv dbus dbus-user-session sudo curl ca-certificates openssl
RUN useradd --create-home --shell /bin/bash me \
    && echo 'me ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/me
# Stands in for Tailscale, with the address this machine has on the network.
RUN printf '#!/bin/sh\nhostname -I | cut -d " " -f 1\n' >/usr/local/bin/tailscale \
    && chmod +x /usr/local/bin/tailscale
CMD ["/sbin/init"]
DOCKER
machine=$(docker run --detach --privileged --volume "$work/release:/release:ro" skipper-machine)
clean_up() {
    result=$?
    if [ "$result" != 0 ]; then
        docker exec "$machine" journalctl --no-pager --lines 60 || true
    fi
    docker rm --force "$machine" >/dev/null
    exit "$result"
}
trap clean_up EXIT
as_me() {
    docker exec --user me --env HOME=/home/me --env SKIPPER_RELEASES "$machine" "$@"
}
refuses() {
    if answer=$(as_me sh /release/install-linux.sh 2>&1) || ! echo "$answer" | grep "$1"; then
        echo "It did not refuse with: $1" >&2
        echo "$answer" >&2
        exit 1
    fi
}
until docker exec "$machine" systemctl is-active --quiet multi-user.target; do sleep 0.5; done

# A changed server is refused, and so is a changed list.
as_me mkdir /home/me/bad
as_me cp -r /release/. /home/me/bad
as_me sh -c 'for file in /home/me/bad/skipper-server-*; do printf x >>"$file"; done'
export SKIPPER_RELEASES=file:///home/me/bad
refuses "The download is not what Skipper released"
as_me sh -c 'echo >>/home/me/bad/server.json'
refuses "The release was not signed by Skipper"
as_me test ! -e /home/me/.skipper

export SKIPPER_RELEASES=file:///release
as_me sh /release/install-linux.sh --name "Test server"
# Running it again keeps everything as it is.
as_me sh /release/install-linux.sh

export SKIPPER_PAIR_COMMAND="docker exec --user me --env HOME=/home/me $machine \
    /home/me/.skipper/current/skipper-server pair"
export SKIPPER_RESTART_COMMAND="docker restart $machine"
cargo test --test elsewhere -- --ignored
