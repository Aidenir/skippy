# Linear

A project can start from a Linear ticket. The server imports the ticket with its subtickets, keeps its copy up to date, and writes back what it did. The code is in `crates/server/src/linear`.

It is not connected to projects yet, so for now the server only has the commands below.

## The key

```sh
skipper-server linear connect      # asks for a personal API key, checks it and keeps it
skipper-server linear status       # the workspace and the user
skipper-server linear disconnect
```

On a Mac the key is in the Keychain. Elsewhere it is in `~/.skipper/linear-key`, which only the user can read. It is sent to Linear and nowhere else: not to apps, not to agents and not to the log.

The Keychain knows the program by its signature. After a build with another signature, macOS asks whether it may read the key.

## Reading

- About once a minute the server asks for known tickets, and those directly below them, that changed since the last time. That is one request for up to 200 tickets, unless many changed.
- Once an hour it reads all of them, because Linear does not report deleted tickets as changed.
- Each time it asks for the last five minutes again. A change can otherwise be missed if Linear saved it while the last answer was on its way.
- A ticket's text is written by other people. An agent has to get it marked as such.

## Writing

Skipper writes two things: the state, and links to pull requests. Just before each write it reads the ticket again and checks these rules:

- **Only tickets assigned to the user.** Others are never changed, and neither are tickets without an assignee.
- **The latest change wins.** If someone changed the state after Skipper decided on its own, theirs stays.
- **Only forward.** A ticket that is further along stays there. A closed one is never opened again.
- **Links are added once.** Linear's own GitHub connection may have added the same link, and that one is kept.

States have other names in each team, so Skipper chooses by kind. "In review" has no kind in Linear. It is the started state with "review" in its name, and without one the ticket stays in progress.

A write stays in the queue until Linear has given a final answer. If the answer is lost, the next try sees that it worked. One case is not handled: if Skipper decides on the next state in the seconds while that answer is being lost, it takes its own change for someone else's and skips that one step.

## When something is wrong

| What happens | Result |
| --- | --- |
| No connection, or Linear is down | It tries again every minute. |
| Too many requests | It sends nothing until the time Linear gives, and at most an hour. |
| The key no longer works | It stops, and needs `linear connect` again. |
| Linear refuses one write | That write is dropped with the reason, and the others go on. |

## Tests

`crates/server/tests/linear` has a stand-in for Linear. It checks every request against `schema.graphql`, which is cut out of Linear's published schema, so a field that Linear does not have fails the test. When a request needs something new, copy it from [the original](https://github.com/linear/linear/blob/master/packages/sdk/src/schema.graphql).

One more test runs only on request, because it changes a real ticket and everything below it that is assigned to you. `real.rs` says how.
