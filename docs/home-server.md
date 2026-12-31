# A server on another machine

Skipper's server can run on a Linux machine at home, such as a mini PC, so that agents work on while your Mac sleeps. It needs systemd, and a system from 2022 or later, such as Ubuntu 22.04 or Debian 12.

A paired device can do anything your user can do on that machine. Give the server a user of its own if it holds other things you care about.

## 1. Connect the machines

[Tailscale](https://tailscale.com) gives your machines a private network, also when you are not at home. Install it on the Mac, and on the server:

```sh
curl -fsSL https://tailscale.com/install.sh | sh
sudo tailscale up
```

Then turn off key expiry for the server on Tailscale's page of machines. Otherwise it drops off the network after about six months.

Never open Skipper's port on your router.

## 2. Sign in the agents

Do this on the server, as the user who will run Skipper. Everything keeps its own login, and Skipper never sees them.

| Tool | How to sign in |
| --- | --- |
| Claude Code | Run `claude`, open the link it shows on any machine, and paste the code. |
| Codex | Turn on device code login in the security settings of ChatGPT. Then run `codex login --device-auth`, and enter the code on the page it names. |
| OpenCode | Run `opencode auth login`, and choose the service whose models it should use. |
| Pi | Run `pi`, type `/login`, and choose the service whose models it should use. |
| GitHub | Run `gh auth login`, then `gh auth setup-git`, so that agents can push. |

Git also needs a name and an address for commits: `git config --global user.name` and `user.email`.

## 3. Install Skipper

As the same user:

```sh
curl -fsSL https://github.com/Aidenir/skippy/releases/latest/download/install-linux.sh | sh
```

It checks that the server comes from Skipper, starts it now and after every restart, and shows a link. The server listens on the machine's Tailscale address and to the machine itself, and on no other network.

## 4. Pair

Open the link on the Mac within five minutes. For another device, or if it took longer:

```sh
~/.skipper/current/skipper-server pair
```

### An Android phone

The phone needs Tailscale too, signed in to the same account. Show a code on the server and scan it in the app:

```sh
~/.skipper/current/skipper-server pair --qr
```

The code has the address that the server listened on first. If that is `127.0.0.1`, add `--address "$(tailscale ip -4):7420"`.

The app stays connected in the background to tell when an agent needs you, without any service on the internet in between. Android can still cut that off while the phone sleeps, so the app's settings offer to allow it.

## Later

```sh
~/.skipper/current/skipper-server update       # the newest version, without stopping agents
~/.skipper/current/skipper-server uninstall    # stops it, and keeps your chats
journalctl --user -u skipper.service           # what the server has to say
```

To change the address, for example because Tailscale was not connected yet, run the install command again with the options after `sh -s --`:

```sh
curl -fsSL https://github.com/Aidenir/skippy/releases/latest/download/install-linux.sh |
    sh -s -- --listen "$(tailscale ip -4):7420" --listen 127.0.0.1:7420
```

The server waits for Tailscale after a restart: it tries again every two seconds until the address exists.
