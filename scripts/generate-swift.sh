#!/usr/bin/env bash
# Regenerates the Swift types from the Rust definitions in crates/protocol.
# Needs: cargo install typeshare-cli --version 1.13.4 --locked
set -euo pipefail
cd "$(dirname "$0")/.."

want="1.13.4"
have="$(typeshare --version | awk '{print $2}')"
if [[ "$have" != "$want" ]]; then
  echo "typeshare $want is required, found $have" >&2
  exit 1
fi

typeshare crates/protocol/src --lang=swift --config-file=typeshare.toml \
  --output-file=swift/SkipperProtocol/Sources/SkipperProtocol/Generated.swift
