# Skipper

Skipper runs coding agents on your own machines, organised as projects and tasks. It has a Rust server and native apps.

It is at an early stage and not ready to use.

## Layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | The messages the server and clients exchange, in Rust |
| `swift/SkipperProtocol` | The same messages as a Swift package, mostly generated |
| `apps/mac` | The Mac app |
| `apps/android` | The Android app. `core` has everything but the screens, and needs no Android tools |
| `docs/protocol.md` | How the messages fit together |
| `crates/server` | The server, and a fake agent to try it with |
| `docs/server.md` | How the server works |
| `release`, `docs/releases.md` | How releases are made, and how Skipper updates itself |
| `docs/home-server.md` | Running the server on another machine |
| `docs/linear.md` | How tickets are kept in sync with Linear |

## Working on it

Rust comes from [rustup](https://rustup.rs), which picks the right version by itself. The tests also need [GitHub's `gh`](https://cli.github.com), but no login.

```sh
cargo test --workspace
swift test --package-path swift/SkipperProtocol   # on a Mac
```

After changing a message, regenerate the Swift and Kotlin types and the shared examples:

```sh
cargo install typeshare-cli --version 1.13.4 --locked   # once
scripts/generate-swift.sh
scripts/generate-kotlin.sh
UPDATE_FIXTURES=1 cargo test -p skipper-protocol
```

Some tests run the real Claude Code, Codex, OpenCode and Pi against a stand-in for the model. They need those programs, but no account:

```sh
cargo test -p skipper-server --test claude -- --ignored
cargo test -p skipper-server --test codex -- --ignored
cargo test -p skipper-server --test opencode -- --ignored
cargo test -p skipper-server --test pi -- --ignored
```

To try the server without a real agent:

```sh
cargo build
target/debug/skipper-server --data-dir /tmp/skipper run --fake-agent target/debug/skipper-fake-agent
target/debug/skipper-server --data-dir /tmp/skipper pair   # in another terminal
```

The second command prints a link that pairs one device. What the fake agent does depends on the message, such as `count 20`, `permission`, `subagent`, `question`, `shell` or `crash`.

If Claude Code, Codex, OpenCode or Pi is installed and signed in, the server offers it too. `docs/server.md` says what they may do.

### Android app

It needs Android 12 or later on the phone, and Java 17 or later and the Android SDK to build.

```sh
cd apps/android
./gradlew :app:assembleDebug          # makes app/build/outputs/apk/debug/app-debug.apk
./gradlew test lint
./gradlew -PcoreOnly :core:test       # without the Android SDK
```

With `SKIPPER_SERVER` set to the path of a built `skipper-server`, the tests of `core` also talk to the real server. Pairing a phone is in `docs/home-server.md`.

### Mac app

It needs macOS 15 or later and Xcode's command line tools.

```sh
apps/mac/scripts/build-app.sh                        # makes apps/mac/build/Skipper.app
swift test --package-path apps/mac
```

To use it, with the server on the same Mac:

```sh
apps/mac/scripts/install.sh
```

This builds both, puts `Skipper.app` in `/Applications`, starts the server at every login and opens the app. Run it again for a new build. Once there are releases, the app updates itself. To remove it, quit the app and run:

```sh
~/.skipper/current/skipper-server uninstall
rm -r /Applications/Skipper.app
```

Your chats stay in `~/.skipper`.

The app can also show example data without any server.

Licensed under the [MIT License](LICENSE).
