# Skipper

Skipper runs coding agents on your own machines, organised as projects and tasks. It has a Rust server and native apps.

It is at an early stage and not ready to use.

## Layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | The messages the server and clients exchange, in Rust |
| `swift/SkipperProtocol` | The same messages as a Swift package, mostly generated |
| `apps/mac` | The Mac app |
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

### Mac app

It needs macOS 15 or later and Xcode's command line tools.

```sh
apps/mac/scripts/build-app.sh                        # makes apps/mac/build/Skipper.app
swift test --package-path apps/mac
swift run --package-path apps/mac skipper-fake-server   # a server to pair with, whose agent only pretends
```

The app can also show example data without any server.

Licensed under the [MIT License](LICENSE).
