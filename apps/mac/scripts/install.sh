#!/bin/sh
# Builds Skipper and installs it for the signed-in user: the app in /Applications, with the server
# inside it, and a launch agent that keeps the server running. Run it again to update.
set -eu
cd "$(dirname "$0")/.."

label=io.github.aidenir.skipper.server
app=/Applications/Skipper.app
server=$app/Contents/MacOS/skipper-server
agent=$HOME/Library/LaunchAgents/$label.plist
log=$HOME/Library/Logs/Skipper/server.log

if pgrep -xq Skipper; then
    echo "Skipper is open. Quit it, and run this again." >&2
    exit 1
fi

(cd ../.. && cargo build --locked --release --bin skipper-server)
scripts/build-app.sh
cp ../../target/release/skipper-server build/Skipper.app/Contents/MacOS/
codesign --force --sign - build/Skipper.app/Contents/MacOS/skipper-server
codesign --force --sign - build/Skipper.app

# Agents keep working while the server is replaced.
launchctl bootout "gui/$(id -u)/$label" 2>/dev/null || true
rm -rf "$app"
ditto build/Skipper.app "$app"

mkdir -p "$(dirname "$agent")" "$(dirname "$log")"
rm -f "$agent"
plutil -create xml1 "$agent"
plutil -insert Label -string "$label" "$agent"
plutil -insert ProgramArguments -array "$agent"
plutil -insert ProgramArguments.0 -string "$server" "$agent"
plutil -insert ProgramArguments.1 -string run "$agent"
plutil -insert ProgramArguments.2 -string --name "$agent"
plutil -insert ProgramArguments.3 -string "$(scutil --get ComputerName || hostname -s)" "$agent"
# Agents need the tools that the user has, and launchd's own PATH is very short.
plutil -insert EnvironmentVariables -dictionary "$agent"
plutil -insert EnvironmentVariables.PATH -string "$PATH" "$agent"
plutil -insert RunAtLoad -bool true "$agent"
plutil -insert KeepAlive -bool true "$agent"
# Without this, launchd would stop the agents together with the server.
plutil -insert AbandonProcessGroup -bool true "$agent"
plutil -insert StandardErrorPath -string "$log" "$agent"

# The old server can take a moment to leave.
tries=0
until launchctl bootstrap "gui/$(id -u)" "$agent" 2>/dev/null; do
    tries=$((tries + 1))
    if [ "$tries" -ge 20 ]; then
        echo "The server could not be started. Its log is $log" >&2
        exit 1
    fi
    sleep 0.5
done

tries=0
until link=$("$server" pair 2>/dev/null); do
    tries=$((tries + 1))
    if [ "$tries" -ge 40 ]; then
        echo "The server did not start. Its log is $log" >&2
        exit 1
    fi
    sleep 0.5
done

echo "Installed $app. The server's log is $log"
fingerprint=${link#*fingerprint=}
fingerprint=${fingerprint%%&*}
if grep -qs "$fingerprint" "$HOME/Library/Application Support/Skipper/servers.json"; then
    open -a "$app"
else
    # Opens the pairing screen with the link filled in.
    open -a "$app" "$link"
fi
