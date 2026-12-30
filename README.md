# Skipper

Skipper runs coding agents on your own machines, organised as projects and tasks. It has a Rust server and native apps.

It is at an early stage and not ready to use.

## Layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | The messages the server and clients exchange, in Rust |
| `swift/SkipperProtocol` | The same messages as a Swift package, mostly generated |
| `docs/protocol.md` | How the messages fit together |

## Working on it

Rust comes from [rustup](https://rustup.rs), which picks the right version by itself.

```sh
cargo test --workspace
swift test --package-path swift/SkipperProtocol   # on a Mac
```

After changing a message, regenerate the Swift types and the shared examples:

```sh
cargo install typeshare-cli --version 1.13.4 --locked   # once
scripts/generate-swift.sh
UPDATE_FIXTURES=1 cargo test -p skipper-protocol
```

Licensed under the [MIT License](LICENSE).
