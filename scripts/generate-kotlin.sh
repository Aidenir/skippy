#!/usr/bin/env bash
# Regenerates the Kotlin types from the Rust definitions in crates/protocol.
# Needs: cargo install typeshare-cli --version 1.13.4 --locked
set -euo pipefail
cd "$(dirname "$0")/.."

want="1.13.4"
have="$(typeshare --version | awk '{print $2}')"
if [[ "$have" != "$want" ]]; then
  echo "typeshare $want is required, found $have" >&2
  exit 1
fi

out=apps/android/core/src/main/kotlin/skipper/protocol/Generated.kt
typeshare crates/protocol/src --lang=kotlin --config-file=typeshare.toml \
  --java-package=skipper.protocol --output-file="$out"

# A case such as `data class Pair(val data: Pair)` would hold itself instead of the message
# with that name, so the type needs its whole name. Kotlin's own String stays as it is.
perl -pi -e 's/^(\tdata class \w+\(val data: )(?!String\))(\w+\))/$1skipper.protocol.$2/' "$out"
