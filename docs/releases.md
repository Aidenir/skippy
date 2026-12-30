# Releases and updates

## Making a release

1. In a pull request, change `version` in `Cargo.toml`, run `cargo update --workspace`, and write what is new in `release/notes.md`. The app shows that text before it updates.
2. After merging it, start the **Release** workflow on `main`.
3. Approve the step **Sign and publish** when GitHub asks.

GitHub builds the app for both kinds of Mac and the server for Linux. Nothing that builds code can see the keys. The last step has them, and only signs.

| File in a release | What it is for |
| --- | --- |
| `Skipper-VERSION.zip` | The Mac app, with the server in it |
| `appcast.xml` | Where installed apps look for a new version |
| `skipper-server-TARGET` | The server for Linux |
| `server.json`, `server.json.sig` | Where installed servers look for a new version |

## Keys

There are two, made once by `release/make-keys.sh`:

- **The update key** signs every file above that something downloads. Installed versions refuse anything else. `release/public-key.txt` is its public half, and is built into the app and the server.
- **The certificate** signs the app, so that macOS sees the same program in every version and keeps the permissions it was given. It is not from Apple, so macOS blocks the app once, when it is first installed.

They are secrets of the GitHub environment `release`, which only works on `main` and needs an approval: `UPDATE_KEY`, `CERTIFICATE` (in base64) and `CERTIFICATE_PASSWORD`. If the update key is lost, everyone has to install Skipper by hand again.

## Installing by hand

On a Mac, unzip the app, move it to Applications, and allow it once:

```sh
xattr -dr com.apple.quarantine /Applications/Skipper.app
```

It sets up its own server when it opens. On Linux, download `skipper-server-TARGET` and make it a program:

```sh
chmod +x skipper-server-*
./skipper-server-* install                          # or: install -- --listen 100.64.0.1:7420
loginctl enable-linger                              # keeps it running while you are signed out
~/.skipper/current/skipper-server update            # later, for a new version
```

## How an update goes

The app updates itself with [Sparkle](https://sparkle-project.org). When the new app opens, it runs `skipper-server install` from its own bundle. On Linux, `skipper-server update` downloads and checks the server first. From there it is the same:

1. The new server is copied to `~/.skipper/versions`, and has to say its version.
2. The old server stops, and its database is copied. Agents keep working, because their holders are not part of the server.
3. `~/.skipper/current` points to the new version, and the new server starts **on trial**. It updates the database and claims its addresses, but talks to no app and no agent yet.
4. If that works, it goes on as the server. If it fails or takes longer than two minutes, the old version and the copied database come back, and the app says why.

`~/.skipper/switch.json` exists while this is undecided. If the machine loses power then, the next `install` finishes the job.

For this to keep working from version to version:

- A new server has to understand the holders that older servers started, so messages to and from holders can only gain things.
- A migration that shipped never changes.
- `prepare` in `main.rs` must not do anything that putting back the database does not undo.

`scripts/test-update-mac.sh` and `scripts/test-update-linux.sh` run a whole update on GitHub while an agent works.
