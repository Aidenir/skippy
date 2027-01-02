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

On a Mac the app does this. On Linux an app can ask for the update too, and then the server runs the same steps itself. The server gets the `PATH` of the user's own shell, so that agents find the same tools. Options for `run` go after `--`, and stay until they are given again.

On a Mac, `awake.rs` runs `caffeinate -i` while an agent works, so that the Mac does not fall asleep by itself. The screen may turn off, and closing the lid still puts it to sleep.

Agents update themselves. `versions.rs` looks every hour which versions are installed, and apps can show when one is not the version that Skipper was tested with.

## What waits for the user

Agents do not ask for permission, with these exceptions, which count for every chat and for subagents:

- merging a pull request, setting it to merge by itself or adding it to a merge queue
- pushing to the repository's default branch, or deleting it
- changing branch protection or rulesets
- pairing a device with Skipper, changing the server, or opening its data folder outside `work/`

Skipper reads each command for these, also inside longer commands and `sh -c`, and in `curl` to GitHub. When it cannot tell what a command does, such as one with an unknown variable, or one that hands text to another program, it asks if the command mentions a merge or a push. So a question can be unneeded. This keeps an agent from merging by mistake. It is no protection against a program that hides what it does, such as a script file. For that, protect the branch on GitHub.

Skipper refuses deletions that are almost certainly a mistake, such as `rm -rf /` or `rm -rf "$X"/*`, and tells the agent why. An agent's own questions and plans always reach the user.

## Drivers

A driver translates between one kind of agent and Skipper. `crates/server/src/driver.rs` has the interface. A driver keeps nothing in memory: what it needs to remember is saved with the output it came from.

### Claude

`claude` runs the Claude Code that is installed on the machine, in its scripted mode. Claude Code uses its own login. Skipper never sees it, and offers no way to sign in: run `claude` once in a terminal for that. API keys in the server's environment are not passed on, so that Claude runs on the user's plan and not on a key.

- **Permissions.** Claude Code asks Skipper before every command, before every tool of a connected server and before it changes files outside the folder, also if the user's own settings or Claude's own sandbox allow those. See "What waits for the user".
- **Hooks.** Claude Code runs the hooks of the repository it works in without asking, so only start chats in folders you trust. In projects, Skipper asks about each repository first.
- **Messages during a turn** join it when Claude next uses a tool. Otherwise they wait for the next turn.
- **Being cut off.** Skipper sends Claude a short message that tells it to continue. Claude Code saves a new conversation a moment after it begins. If it is killed before that, the chat stops as `failed` and the message has to be sent again.
- **Model, effort and planning.** Claude is told about them just before the next message, while it keeps running. Fast mode works the same way, and Claude only uses it when the chat's settings say so. What it offers comes from Claude Code itself, asked without a message to the model. A plan is a request that the user approves or sends back. Until it is approved, Skipper only lets commands through that it knows to change nothing, and refuses the rest without a question.
- **Files.** Claude sees pictures right away, and gets the path of every file. It may read the folder of sent files without asking.
- **Waiting messages.** Claude Code holds messages that arrive during a turn. To change or remove one, the server asks for it back first, and the user hears if Claude was faster.
- **Paid extra usage.** A notice appears in the chat when Claude goes past the plan's limit and starts to use it. The chat goes on, but automatic work pauses. See "Plan limits".
- **Versions.** The server warns in its log when Claude Code is not the version Skipper was tested with. That version is in `claude_driver.rs` and in the checks on GitHub, which run it against a stand-in for the model.

`claude` is looked for in `PATH`, `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, and then in every Node version that nvm has installed, the newest first. An agent from such a version runs with its own Node. `run --claude <path>` picks another one.

### Codex

`codex` runs the Codex that is installed on the machine, as `codex app-server`. Codex uses its own login and settings. Skipper never sees the login: run `codex` once in a terminal to sign in. API keys in the server's environment are not passed on.

- **Permissions.** Codex runs without its sandbox and asks Skipper before every command and change. See "What waits for the user". Two settings in the user's own `~/.codex` go before that, and Skipper cannot see past them: a rule that allows a command, which "always allow" in Codex saves, and a connected server whose tools are set to `approve`. A notice in a new chat names those that could let such a thing through.
- **Model, effort and fast mode** go with every message, also when the chat uses the defaults, because Codex would otherwise keep what it was told last. The defaults are the ones in the user's own Codex settings. Fast mode is only on when the chat's settings say so, because it uses up the plan sooner. A message that joins a running turn does not change them until the next turn.
- **Files.** Codex sees pictures right away, and gets the path of every file.
- **Skills** are the commands that Codex offers. A message that starts with `/` and the name of one is given to Codex with its own `$` mark.
- **Projects.** The project's instructions and Skipper's tools are part of the message that opens the conversation, so nothing in the user's `~/.codex` changes, and the tools' key is on no command line.
- **Shells to type into.** Codex does not ask about what it types into a running command, so Skipper refuses commands that only open a shell.
- **Messages during a turn** join it right away. Codex drops a message that it has not taken in when the turn is interrupted, so Skipper gives it again.
- **Commands and subagents** can go on after their turn. A command then becomes a background shell. An interrupt stops the subagents that are working, but Codex lets running commands finish.
- **Being cut off.** Skipper sends Codex a short message that tells it to continue, as with Claude.
- **Paid credits.** A notice appears in the chat when the plan's limit is reached and the account has credits, because Codex may then use them. The chat goes on, but automatic work pauses. See "Plan limits".
- **Not supported yet.** Skipper refuses questions that ask for a secret, and forms and links from tool servers. A notice in the chat says so.
- **Versions.** The same as for Claude. The version is in `codex_driver.rs`.

`codex` is looked for in the same places as `claude`. `run --codex <path>` picks another one.

### OpenCode

`opencode` runs the OpenCode that is installed on the machine, as `opencode acp`. It has to be version 2.6.7 or later, and the chat says how to update an older one. Older ones ignore settings that Skipper relies on: in 2.0.30 they do not make it ask first when the user's own settings allow everything, and do not keep it off its free online models. `tests/opencode.rs` shows whether a version does all it should. OpenCode uses its own logins and settings. Skipper never sees the logins: run `opencode auth login` once in a terminal to choose a service. The keys `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` in the server's environment are not passed on, but a key that the user gave to OpenCode is billed as usual.

- **Free online models.** OpenCode has some of its own that need no login, and uses one until it knows the user's models, which can take a while after a slow start. What the user says must not go to a service they did not choose. So Skipper turns these models off (`OPENCODE_DISABLE_FREE_MODELS`) in every chat where the user did not pick one, also if one is the usual model in OpenCode's own settings. OpenCode is started again when the user picks one. Check that this still works with each new version, because OpenCode does not document it: `only_a_user_who_picks_a_free_online_model_gets_one` does.
- **Permissions.** OpenCode asks Skipper before everything it does, also if the user's own settings allow it. See "What waits for the user". It can call the tools of connected servers from a short script, and then it only shows the script. So Skipper reads the script, and asks if it could merge or push, or if it puts the name of a tool together.
- **A no** ends OpenCode's turn without telling the model why. Skipper then continues the turn with the reason.
- **Model and effort** go with the next message. What it offers comes from OpenCode itself, which means picking every model once in a conversation that is deleted again. There is no fast mode.
- **Planning first.** OpenCode in this mode has no way to ask the user about a plan. So Skipper tells it with every message to look around only, and to mark the finished plan in its answer, which the user then approves or sends back. Until then, Skipper refuses everything that could change something, as with Claude.
- **Files.** OpenCode sees pictures right away, and gets the path of every file.
- **Projects.** Skipper's tools and the project's instructions are given to that one process, beside the user's own, so nothing in the user's OpenCode settings changes.
- **Messages during a turn** join it, and cannot be changed or taken back.
- **Commands and subagents** can go on after their turn. OpenCode does not say when it is done with their results, so that turn ends after a short silence. An interrupt does not stop a subagent, but it gets no more permissions.
- **Being cut off.** Skipper sends OpenCode a short message that tells it to continue, as with Claude.
- **Not supported yet.** OpenCode has no plan limits to show, and no second model that checks what the user said. The user gets the question instead.
- **Versions.** The same as for Claude. The version is in `opencode.rs`.

`opencode` is looked for in the same places as `claude`, and in `~/.opencode/bin`. `run --opencode <path>` picks another one.

### Pi

`pi` runs the [Pi](https://pi.dev) that is installed on the machine, as `pi --mode rpc`. It has to be version 1.1 or later, and an older one is told how to update. Pi uses its own logins and settings. Skipper never sees the logins: run `pi` once in a terminal and type `/login`. As with OpenCode, the keys `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` in the server's environment are not passed on.

- **Permissions.** Pi never asks before it does something. So Skipper loads an extension into it, `pi_extension.js`, which asks Skipper before every tool call. See "What waits for the user". If the extension does not start, Skipper gives Pi no message at all.
- **A no** comes with its reason, and Pi goes on with the rest.
- **Model and effort** go with the next message, and do not change what Pi uses elsewhere. There is no fast mode.
- **Planning first.** Pi has no way to ask the user about a plan. So Skipper tells it with every message to look around only, and to mark the finished plan in its answer, which the user then approves or sends back. Until then, Skipper refuses everything that could change something, as with Claude.
- **Files.** Pi sees pictures right away, and gets the path of every file.
- **Projects.** Skipper's tools and the project's instructions are given to that one process, beside the user's own, so nothing in the user's Pi settings changes. Pi only loads extensions and settings from a repository if the user trusted that folder in Pi itself.
- **Extensions.** The user's own extensions work. When one asks something, the chat shows the question.
- **Being cut off.** Skipper sends Pi a short message that tells it to continue, as with Claude.
- **Not supported yet.** Pi has no plan limits to show, and no second model that checks what the user said. The user gets the question instead.
- **Versions.** The same as for Claude. The version is in `pi_driver.rs`.

`pi` is looked for in the same places as `claude`. `run --pi <path>` picks another one.

### More agents

OpenCode speaks the [Agent Client Protocol](https://agentclientprotocol.com), as many other agents do. `acp_driver.rs` has everything that comes from the protocol. To add another agent, implement `AcpAgent` as `opencode.rs` does, with how to start it, how to sign in and what its tools do, and add it to the list in `main.rs`.

### Plan limits

The server asks Claude and Codex how much of the user's plan is used up, and shows every limit they report. For that it starts each of them for a moment, outside any chat and without a turn, so asking uses none of the plan. It asks every two minutes while agents work, and otherwise every ten. An agent that is not installed, not signed in or not on a plan has no limits to show.

When a limit that covers everything is reached, Skipper starts nothing with that agent that the user did not just ask for, and asks whether to wait or to go on. Tasks that agents want to start meanwhile wait, and start by themselves when the limit resets or the user goes on. Work that is already running goes on, and so do the user's own messages and the tasks they start. Going on counts until the limit resets, so the next limit pauses again.

The user can also allow going past the limit for good, in a chat, a task, a project or everywhere. Work that comes from there goes on without a question, and the rest still pauses. Once the user takes that back, the pause counts again.

Claude Code marks this question as experimental. If it stops working after an update, the last known limits stay, with the time they were read.

### Switching agents

The user can give a chat to another agent. If one is working, the switch waits for the end of its turn, unless the user also interrupts it. Messages that it has not read go to the next one. `switching.rs` does this, and `brief.rs` writes what the new agent is told.

- **The brief comes with the next message.** It has the first message, what the user wrote since, the attached files with their places, the files that were changed, the open steps of the plan and the last reply. No model writes it, long texts are shortened, and outputs are left out, because the agent can look those up. It stays below about 14,000 characters.
- **An agent that comes back continues its own conversation**, and hears only what it missed. If that conversation is lost, it gets a brief of the whole chat.
- **Choices belong to the agent.** Each keeps its model and effort in a chat, and starts with the user's defaults. Whether to plan first stays with the chat, unless the new agent cannot do that.
- If the old agent's process died while it worked, the new one goes on with that work right away.

### Fake agents

`skipper-fake-agent` acts out what real agents do, without a model. `fake` behaves like Claude: it lets messages wait during a turn, and continues by itself after it was cut off. `fake-steering` behaves like Codex: messages join the turn, and it waits to be told to continue. Both are offered only with `--fake-agent`.

## Projects

A project has a chat of its own, which plans, and tasks, each with its own agent. `docs/protocol.md` has the details that apps need.

- **Starting a task** creates its chat, and gives the agent the task's title, description and ticket as the first message. Text from a ticket is marked as written by others.
- **A task's status** is worked out again whenever one of its chats, pull requests, subtasks or its ticket changes. Nobody sets it.
- **Trust.** Skipper asks once about each repository, because its scripts and hooks can run on this machine. Until the user has decided, the project's agents do not start, and their chats show `needsYou`. In a refused repository no agent gets a worktree.

### Worktrees

An agent asks for a worktree, and the server makes it inside the task's folder, on a new branch from the newest state of the main branch. The user's own checkout is never touched. A task has at most one worktree for each repository.

When the task is done or closed and its agents are quiet, the server removes the worktree. If files are not committed or commits are not pushed, it is `kept` instead, with the reason, and checked again every five minutes. Only the user can have it removed anyway, from an app, and only while exactly what they saw would get lost. Files that git ignores do go, and the branch stays in the repository.

### Start folders

The user can keep several folders to start work in, such as one with all repositories of a company and one that is a single program. `start_folders.rs` puts a file `SKIPPER.md` in each, which says what the folder is about. The first version lists the repositories in it, with the first line of their readmes. Agents that start there get the file with their instructions, and correct it when they learn something lasting. Skipper never replaces it, and git is told to leave it out of commits, with a line in `.git/info/exclude`.

A project that starts in a repository uses it. In any other start folder the project begins without repositories, and its agents hear which ones are there. They get those that the user trusts without a question, and the others after a yes. One that the user took out of the project needs a yes again, and so do all when the user wants to be asked. The real path counts, so a link does not lead to a repository elsewhere.

### More repositories

A project can use every repository on the machine, but an agent has to ask for one that is not in its project yet, unless it lies in the project's start folder. `wider_scope.rs` puts that to the user, unless they have allowed it for good. A yes also counts as trust in that repository. A no holds until the user adds it themselves or allows it.

`cloning.rs` clones with the user's own git, and with the login of `gh` where git has none for GitHub. The new folder only gets its name once it is complete.

### Changes

An app can ask for the files that changed and then for one file at a time. `changes.rs` answers without touching the worktree.

- **In a worktree** it is everything since the branch left the main branch: commits, whether pushed or not, and what is not committed, also new files. `git diff` does the work, with a copy of git's index in which new files are noted.
- **In a pull request** it is what GitHub shows, read with the server's account. The list is read again each time it is asked for, and the contents of its files come from that same answer.
- A change of more than 512 KB, or in a file of more than 8 MB, is listed but not sent. The same goes for files that are not text. At most 1000 files are listed.

### Setup commands

A repository can have a command that prepares each new worktree, such as `pnpm install`. Only the user sets it, in the app. It is in `setup.rs`.

- It runs in the new worktree with the user's own shell, as if they had typed it, but with nobody to answer questions. `CI` is `true`.
- `$SKIPPER_REPOSITORY` is the user's own checkout, for files that are not in git: `cp "$SKIPPER_REPOSITORY/.env" .`
- A holder runs it, so it goes on when the server restarts. It is stopped after an hour, or when the task is over.
- `create_worktree` waits up to 45 seconds for it, because Codex gives up after a minute. After that, or if the command fails, the agent gets the folder and is told how things are.

A repository can suggest a command in the file `.skipper/setup`. Anyone who can change the repository can change that file, so Skipper only shows it. It runs once the user has taken it over, and later changes to the file do not matter. A suggestion with invisible letters is not shown.

### Web pages

`web_pages.rs` finds the web pages that agents have running or that the user started in a terminal, such as a site in development. It looks at the ports that the processes of agents and terminals listen on, and asks each new one for a page once in a while until it gets one, for about a minute. Only what answers with a page or sends the browser on to one is shown.

### Tools for agents

The app calls a project a trip, and so does everything that Skipper says to users and agents. The code and the connection format say project. Users may say both, so agents are told that they mean the same.

Agents in a project get a few tools from Skipper, in `agent_tools.rs`: create, start and list tasks, get a worktree, report progress and register a pull request. The project's own chat does no work itself. It can pass what the user asks for on to a task that exists, also a finished one, with the files the user attached, and read a task's newest messages (`handing_over.rs`). Agents in every chat can also pass on a lasting answer of the user. The agent starts `skipper-server tools` for them, which speaks the Model Context Protocol and passes each call to the server through `tools.sock`.

- Every agent process gets a new key. It opens only that agent's own project, and nothing once the agent has ended. The database only has its hash.
- A call that the server did not answer is made again with the same id, so that restarting the server neither loses it nor does it twice.
- Agents can start at most eight tasks at a time.

Agents may use git and open pull requests without asking, and "What waits for the user" counts here too. These rules stop an agent that forgets, not one that tries, because it has the user's own access. Protecting the branch on GitHub is the stronger guard.

### What Skipper asks first

Merging, starting related tickets and a few other things wait for the user, until the user says that they no longer have to. `standing_answers.rs` keeps those lasting answers, each for a chat, a task, a project or the whole server. The narrowest one counts, and without any, Skipper asks.

- **Said in a chat.** The agent passes on what the user wrote, in whole sentences from their latest message in that same chat. Text from a ticket, a comment, a file or another agent never counts.
- **Checked by a second model.** `permission_check.rs` starts the chat's agent once more, with a mid-sized model, without tools, and without anything to see except that message. The model does not decide. It describes the message in five fixed lines: whether it names this action, whether it is lasting, which place it names, whether it sets a limit, and whether the user has decided it. The server compares that with what the agent claims. Only a complete match counts, and it gets one try for each message. If something does not match, the check cannot run, or the agent has no such check, the user gets a question that shows their message. A message that could hold pasted text, because it is long, has several lines or quotes something, always leads to a question. The user's no to it is final. Nothing counts while a newer message of the user waits for the agent. Every answer that counts appears in the chat with the user's message, and can be undone there.
- **In Codex chats** the question uses the user's plan, but not their settings. Codex always offers a tool that changes files, and refuses to use it here. The user gets the question instead if they have their own `AGENTS.md` for all of Codex, because it would take part in the answer, or if their Codex works with another service.
- **Used by the server.** Agents ask Skipper before they push to the main branch or change a branch's rules. `let_through.rs` answers for the user if they have allowed it, and only for the project's own repositories on github.com. A push that could throw commits away or delete a branch always asks. So does anything that goes to GitHub through a program such as `curl`, or through a tool of a connected server. When it is not clear what a command would do, the user still has to look. Where merging is allowed, an agent of a task that tries it is told that Skipper merges by itself.
- **Taken back.** Once the user has undone an answer, older messages can no longer bring it back.
- **Tickets that were added later.** Anyone in a team can add a ticket below the one the user chose. An agent starts on it only once the user has said yes. The user can also start it in the app.
- **Agents hear about changes** with the next message they get.

The second model can be wrong too, for example about text that the user pasted into their message. That is why every answer is shown.

## Terminals

A terminal has a holder of its own too, started as `skipper-server hold-terminal`. The shell keeps running when the app or the server stops, and ends when the terminal is closed or the machine restarts.

- **The screen.** The holder reads everything the shell writes with a terminal emulator, so it knows what the terminal shows, with the last 5,000 lines above it. An app that opens the terminal gets output that draws exactly that. This is how `vim` still looks right after the server was replaced.
- **Coming back.** The holder also keeps the last megabyte of output as it was. An app that lost its connection only gets what it missed, unless that is more than this or was written for another size.
- **Too much output.** An app that cannot keep up skips to what the terminal shows now. The shell never has to wait for it.
- **Questions.** Programs can ask a terminal things, such as where the cursor is. The holder answers, also when no app is connected.
- **Size.** A terminal has one size. The app that set it last decides.
- **The shell** is the user's own, started as a login shell, so that it finds the user's programs. When it ends, the last screen stays until the user closes the terminal.
- **Closing** ends everything that was started in the terminal. Programs get two seconds to end by themselves.
- **Updates.** A holder keeps running the version it was started with, so its messages in `terminals/holder.rs` have to stay readable for older and newer servers.

A worktree is not removed while a terminal is open in it.

Tickets and search are still being built. Their commands fail with `unsupported`.

## Files

`files.rs` lists, reads and saves files for the editor in the app. All paths go through `cap_std`, which opens a path one step at a time and refuses whatever leaves the folder. A check beforehand would not be enough, because an agent can put a link there right after it.

The version of a file is a hash of its content. A save compares it, and then puts a complete new file in the place of the old one. A change that lands in the instant between those two steps is lost.

## Pull requests

`crates/server/src/github` follows the pull requests of tasks and merges them. A task gets one when an agent or the user adds it, and by itself when it comes from the branch of one of the task's worktrees.

Everything goes through the user's own `gh`, and Skipper never stores a token. A server uses one GitHub account, so that work and private things stay apart. That is the active account of `gh` when the server first connects. It stays the same when `gh` switches to another one, and Skipper never tries the others by itself. To see or change it:

```sh
skipper-server github-account
skipper-server github-account NAME
```

A running server uses the new account within a minute. If the server was started with `GH_TOKEN` or `GITHUB_TOKEN`, that token decides instead.

Besides github.com, Skipper only contacts a GitHub that `gh` has a login for or that `GH_HOST` names. Agents can name any address, and `gh` would send a token from the environment to it.

Anyone can open a pull request in a public repository. One that comes from a copy that the user cannot change never counts as ready, and Skipper does not merge it. Agents can only add pull requests of their project's own repositories.

About once a minute it asks GitHub whether a pull request or its checks changed. Those requests do not count towards the user's limit when nothing did. Only after a change does it read the whole pull request, which counts.

Some changes do not show in the free requests, such as a comment that is resolved. So it also reads in full every minute while there are open comments or GitHub is still deciding, and otherwise every ten minutes.

A pull request is ready to merge when GitHub allows it, all checks have passed, also those that are not required, no review stands in the way and no comments are open. Skipper merges on the user's command, and only the commit the user saw. It refuses when the pull request is not ready, because GitHub lets administrators merge past its rules. If the server is stopped before it could merge, it does so within two minutes of the command or not at all.

Where the user has allowed merging for good, Skipper does it without a command, but only for what an agent made for its own task: the server's account opened the pull request, and its branch is that of one of the task's worktrees. An agent could be talked into adding any other, so those keep waiting for the user, and agents cannot move a pull request from one task to another, or get a worktree with a branch that is already on origin. Every open chat of the task has to allow it. Skipper merges as soon as the pull request is ready and no agent of its task is busy, waiting for an answer or stuck. A new commit first gets two minutes, so that all of its checks can appear. Everything is checked again just before the merge. If something still turns out to be in the way, or GitHub cannot be reached, it looks again a minute later and does not bother the user. If GitHub refuses, the user is told, and Skipper does not try that commit by itself again.

An agent with a shell can merge a pull request by itself with `gh`, whatever it was told. So when one turns out to be merged and Skipper did not do it, the user is told, with the account that did. That can also have been the user on GitHub's website.

What GitHub itself refuses, no agent can do. About once an hour Skipper looks whether the main branch of each repository needs someone's approval, and whether this account can pass that rule. When GitHub does not show all of it, the answer is `unknown`.

To see what Skipper makes of a real one:

```sh
cargo run -p skipper-server --example follow-pull-request -- OWNER/NAME NUMBER
```

### Automatic fixes

`fixes.rs` looks at each open pull request of a task, and gives its problems to the task's agent. It works out what to do from the database alone, and saves a message together with the note that it was sent. So a killed server neither forgets an attempt nor makes it twice.

- **Failing checks** go to the agent once no check is running any more, and only while its chat is quiet. After three attempts, or one that pushed nothing, Skipper asks. The count starts again when every check that had failed has passed.
- **Review comments** go to the agent once, if their author can push to the repository. About all others, bots included, Skipper asks first, and the answer counts for the comment as it was then. The agent does not answer reviewers unless the user has allowed it.
- **Conflicts** are only solved when the user says so.
- **When the plan is used up,** nothing new starts.

A project can switch this off with `automaticFixes`.

## Data

Everything is in `~/.skipper`, which only the user can read. `--data-dir` picks another folder.

| Path | What it is |
| --- | --- |
| `skipper.db` | The database |
| `certificate.pem`, `private-key.pem` | What devices recognise the server by. Without them, every device has to pair again. |
| `linear-account.json`, `linear-key` | The connection to [Linear](linear.md). On a Mac the key is in the Keychain instead. |
| `agents/` | The files of running agents |
| `terminals/` | The files of open terminals |
| `work/` | The folders that the agents of projects work in, with their worktrees |
| `tools.sock` | Where agents reach their tools |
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
