# Connection format

How a Skipper client talks to a server. The messages themselves are defined in `crates/protocol`, and `swift/SkipperProtocol` holds the Swift types generated from them.

## Connection

- One WebSocket over TLS, at `wss://ADDRESS/`. Every client uses it, also the Mac app talking to the server on the same Mac.
- The server's certificate is self-signed. A client accepts exactly the certificate whose SHA-256 fingerprint it got when pairing, and ignores the host name and certificate authorities.
- Each text frame is one JSON message: a `ClientMessage` or a `ServerMessage`, written as `{"type": …, "data": …}`. `data` is left out when a type has none.
- Binary frames carry the bytes of terminals, and nothing else.
- The server refuses every connection that has an `Origin` header, because only web browsers send one.
- Either side can send WebSocket pings to check that the other is still there.

## Pairing and signing in

```
server  hello            versions and a random challenge
client  pair             only the first time, with the code from the pairing link
server  paired           the new device's id
client  signIn           signed with the device's private key
server  welcome          or refused, and then the connection closes
```

`hello` is all that an unpaired device can learn. Anything other than `pair` or `signIn` before `welcome` is refused.

`skipper-server pair` prints a pairing link and nothing else, so the Mac app can run it to pair with the server on its own Mac:

```
skipper://pair?address=127.0.0.1:7420&fingerprint=<64 hex digits>&code=<code>
```

The code works once and for five minutes. The client checks the certificate against the fingerprint **before** it sends the code.

The device creates a P-256 key pair and keeps the private half, in the Secure Enclave where there is one. To sign in it signs this text, with ECDSA and SHA-256:

```
skipper-sign-in
<challenge from hello>
<fingerprint of the certificate on this connection>
<device id>
<protocol version>
```

The lines are joined with single line feeds, with none at the end. `sign_in_text` in Rust and `signInText` in Swift build it.

## Staying up to date

A client sends `subscribe` once, right after `welcome`.

- **Without a cursor**, or with one the server can no longer continue from, it gets a `snapshot` that replaces everything it knew about that server.
- **With a cursor** it gets the events it missed.

`caughtUp` follows, and then new events as they happen. The cursor to save is the log id with the number of the last event the client has handled. Numbers only go up, but they can skip: once a text is complete, the small steps that led to it are dropped from the log.

A change carries the whole new value of the chat, turn, item or request, and replaces the old one with that id. The exception is `textAppended`, which adds to an item's text or a shell's output. If the client does not have that item, it ignores the change.

A chat's items are not in the snapshot. The client asks for them with the `chatItems` query, and asks again after a new snapshot. The result also has the turns and requests that go with the items, so that the chat can show how a turn ended and what the user answered. It takes its place in the event stream: it includes every event sent before it and none sent after it, so the client can replace what it had and carry on.

## Commands

The client picks a unique id for each command. If the connection drops before the result arrives, it sends the same command again with the same id. The server then returns the first result instead of doing it twice.

`messageSaved` means that the message is in the database and survives a restart. The message is `waiting` until the agent has taken it in, and then `delivered`. Some agents take in a message during a turn, others only after it. A message can move down in the chat when it is delivered.

## Turns and requests

- An agent can start a turn by itself, so do not expect a user message before each one.
- A subagent is an item. Its own messages and tool calls have it as `parentId`.
- A request stays open until it is answered or withdrawn, also when the server restarts. `subagentId` says which subagent asks.

## Projects

- A project has a chat of its own, repositories and tasks. A chat with a `projectId` and no `taskId` is that chat. Every other chat in a project belongs to a task. A chat with neither is a quick chat.
- `parentId` makes a task a subtask.
- The server works out a task's `status`. Clients only show it.
- A `ticketId` can arrive before its ticket, because Linear has to be asked first.
- No agent starts in a repository while its `trust` is `undecided` or `refused`.
- Merging, and everything else that waits for GitHub or Linear, answers `done` as soon as it is saved. How it goes shows in the pull request or ticket itself.
- An open pull request without `blockers` can be merged. `mergePullRequest` names the commit the user saw, and does nothing if there are newer ones.
- `findTickets` asks Linear, so its result can come after the results of later messages.

What the server does not do yet fails with `unsupported`.

## Terminals

The terminals themselves are in the event stream. Their bytes are not. A client attaches to a terminal to get them, with a channel number of its own choice, and has to do that again on each connection.

Each binary frame holds:

| Bytes | Content |
| --- | --- |
| 1 | 1 for output, 2 for output after a reset, 3 for input |
| 4 | The channel, highest byte first |
| 8 | Only for output: how much output the terminal had before these bytes, highest byte first |
| The rest | The terminal's own bytes |

- To attach again, the client gives the position after the last byte it has as `after`, and gets the rest. The server can also start over with a reset: the client empties its screen, and the bytes that follow draw it again. The position can then skip ahead.
- A redraw counts like any other output: the position after it is its position plus its length.
- The server answers the questions that programs ask the terminal, such as where the cursor is. A client must not answer them too.
- A terminal has one size, which the last `resizeTerminal` decides. A client that shows a terminal sends its own size first and attaches after that, because a redraw is made for the size at that moment.
- When the shell ends, a client that attaches gets the last screen, and then `terminalDetached`.
- Input is not repeated after a lost connection, because nobody can tell whether it arrived. Input for a channel that is not attached is ignored.
- `terminalDetached` says that nothing more comes on a channel. The client can then use its number again.
- `TerminalFrame` in Rust and in Swift reads and writes these frames.

## Versions

`hello` gives the range of versions the server speaks. The client picks the newest one it also speaks and names it in `signIn`. From the first release on, a server speaks the current version and the one before it.

- **Same version:** adding an optional field, or adding a list that can be ignored. Both sides ignore fields they do not know.
- **New version:** everything else, including a new `type` or a new value in a list of choices, because older clients cannot read those.

Until the first release, a server speaks only the current version, which goes up when an app and a server from before and after a change cannot understand each other. The app then says which of the two to update.

## Agent Client Protocol

The agent types follow the [Agent Client Protocol](https://agentclientprotocol.com) (ACP) where the two overlap, so that a driver for ACP agents can translate its events.

| ACP | Skipper |
| --- | --- |
| `agent_message_chunk`, `agent_thought_chunk` | `agentMessage` and `thought` items, with `textAppended` |
| `tool_call`, `tool_call_update` | `toolCall` item, replaced on each update |
| `plan` | `plan` item |
| `session/request_permission` | `permission` request |
| `elicitation/create` | `questions` request |
| `usage_update` | the chat's `context` |
| Stop reason | the turn's `end` |
| Anything without a counterpart | `other` item, with the original JSON |

ACP's session modes, settings and slash commands have no place here yet. ACP has nothing like `planLimits`.
