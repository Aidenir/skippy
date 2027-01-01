#!/bin/sh
# Takes pictures of the example server in build/Skipper.app, for looking at in a pull request.
set -eu
cd "$(dirname "$0")/.."
mkdir -p build/screenshots

shoot() {
    name=$1
    shift
    build/Skipper.app/Contents/MacOS/Skipper "$@" &
    app=$!
    sleep 6
    screencapture -x "build/screenshots/$name.png" || true
    if ! kill "$app"; then
        echo "The app quit by itself while showing $name" >&2
        exit 1
    fi
    wait "$app" || true
}

shoot chat --example
shoot files --example "--draft=Put the button where @src"
shoot commands --example --draft=/
shoot terminal --example --run=newTerminal
shoot file-list --example --run=toggleFiles
shoot file --example --run=toggleFiles --file=src/gift-cards/balance.ts:9
shoot file-conflict --example --file=src/gift-cards/balance.ts --conflict
shoot changes --example --changes
shoot panels --example --run=newTerminal --run=toggleFiles --run=movePanelLeft --run=movePanelDown --run=widenPanel
shoot palette --example --run=openPalette
shoot palette-search --example --run=openPalette "--type=blance acount"
shoot palette-messages --example --run=openPalette "--type=balance"
shoot web-pages --example --run=toggleChatSidebar
shoot quick-chat --example "--chat=Why is the build slow?"
shoot quick-chat-details --example "--chat=Why is the build slow?" --run=toggleChatSidebar
shoot details-narrow --example --run=toggleFiles --run=toggleChatSidebar
shoot tasks --example --run=toggleTasks
shoot needs-you --example --run=showNeedsYou
shoot new-project --example --run=newProject
shoot new-project-repository --example --run=newProject "--draft=Move the button in @sh"
shoot new-chat --example --run=newChat
shoot repositories --example "--draft=Also look at @"
shoot all-chats --example --run=showAllChats
shoot settings --example --run=general
shoot agent-settings --example --run=agents
shoot shortcuts --example --run=shortcuts
shoot light --example --light
shoot light-changes --example --light --changes
shoot light-file --example --light --run=newTerminal --run=toggleFiles --file=src/gift-cards/balance.ts:9
shoot light-tasks --example --light --run=toggleTasks
shoot light-settings --example --light --run=general
shoot connections --example --run=connections
shoot server-settings --example --run=server
shoot pairing --example --pairing
