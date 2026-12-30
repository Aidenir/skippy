# Server

One server runs per machine, as the signed-in user. It keeps chats, runs agents and answers apps. `docs/protocol.md` describes the connection.

```
app ── WebSocket ── server ── local socket and files ── holder ── agent
                      │
                   database
```

## Agents outlive the server

Each agent has a small process of its own, the **holder**. It is the same program, started as `skipper-server hold`. The holder writes everything the agent says to a file, and passes on input from the server.

- **Output.** The server reads that file. In one database transaction it saves what the output meant and how far it has read. If it is killed, the next server carries on at the same place, so nothing is lost or handled twice.
- **Input.** Messages and answers are saved in the database first, and removed once the holder has written them to the agent. The holder skips anything it has already written.
- **Is it still running?** The holder locks a file for as long as it lives. A free lock means that it is gone.

| What happens | Result |
| --- | --- |
| The server is killed or updated | Agents keep working. The next server reads what it missed. |
| The agent dies during a turn | It is started again once, and continues its conversation. |
| It dies again before finishing a turn | The chat stops as `failed`, with the reason. A new message starts it again. |
| The machine restarts | The same as when an agent dies. |

When an agent dies, its open requests are withdrawn, because the new process cannot take the answers. The agent has to ask again.

A service manager must not stop the holders with the server. For systemd that means `KillMode=process`. For launchd it means `AbandonProcessGroup`. `skipper-server install` sets that up, and `docs/releases.md` explains how a new version takes over.

## In the background

```sh
skipper-server install       # run this version from now on, also after a restart
skipper-server update        # download the newest version and install that
skipper-server uninstall     # stop for good, and keep the data
```

On a Mac the app does this. The server gets the `PATH` of the user's own shell, so that agents find the same tools. Options for `run` go after `--`, and stay until they are given again.

## Drivers

A driver translates between one kind of agent and Skipper. `crates/server/src/driver.rs` has the interface. A driver keeps nothing in memory: what it needs to remember is saved with the output it came from.

The only driver so far is for `skipper-fake-agent`, which acts out what real agents do, without a model. `fake` behaves like Claude: it lets messages wait during a turn, and continues by itself after it was cut off. `fake-steering` behaves like Codex: messages join the turn, and it waits to be told to continue. Both are offered only with `--fake-agent`.

## Data

Everything is in `~/.skipper`, which only the user can read. `--data-dir` picks another folder.

| Path | What it is |
| --- | --- |
| `skipper.db` | The database |
| `certificate.pem`, `private-key.pem` | What devices recognise the server by. Without them, every device has to pair again. |
| `agents/` | The files of running agents |
| `backups/` | A daily copy of the database, for the last seven days, and one from before the last update |
| `versions/`, `current` | The programs of this version and the one before it |

To go back to a backup, stop the server, delete `skipper.db`, `skipper.db-wal` and `skipper.db-shm`, and copy the backup to `skipper.db`. Apps notice and start over.

## Access

The server listens on `127.0.0.1:7420`. `--listen` changes that, and can be repeated to add one private network address. It refuses addresses that mean every network.

```sh
skipper-server pair                 # a link that pairs one device, for five minutes
skipper-server devices              # the paired devices
skipper-server remove-device <id>   # cuts it off at once
```

A paired device can do anything the user can, because it can tell agents what to do.
