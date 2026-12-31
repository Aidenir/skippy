#!/usr/bin/env python3
"""Uses the installed app on a connected phone or emulator, with a real server and its fake agent.

Tries what the tests of the app cannot: the phone's own keys, the connection, and notifications
while the app is not on screen. Takes the folder with the built server, and one for the pictures.
"""

import os
import re
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ElementTree
from collections.abc import Callable
from pathlib import Path

APP = "io.github.aidenir.skipper.debug"
programs, pictures = Path(sys.argv[1]).resolve(), Path(sys.argv[2])
pictures.mkdir(parents=True, exist_ok=True)


def adb(*arguments: str) -> str:
    result = subprocess.run(["adb", *arguments], capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"adb {' '.join(arguments)} failed: {result.stdout}{result.stderr}")
    return result.stdout


def shell(command: str) -> str:
    return adb("shell", command)


def nodes() -> list[ElementTree.Element]:
    # Fails while something on screen still moves.
    subprocess.run(["adb", "shell", "uiautomator dump /sdcard/screen.xml"], capture_output=True)
    text = subprocess.run(["adb", "exec-out", "cat /sdcard/screen.xml"], capture_output=True, text=True).stdout
    try:
        return list(ElementTree.fromstring(text).iter("node"))
    except ElementTree.ParseError:
        return []


def picture(name: str) -> None:
    data = subprocess.run(["adb", "exec-out", "screencap", "-p"], check=True, capture_output=True).stdout
    (pictures / f"phone-{name}.png").write_bytes(data)


def find(words: str, seconds: float = 40, exact: bool = True) -> ElementTree.Element:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        for node in nodes():
            for said in (node.get("text", ""), node.get("content-desc", "")):
                if said == words or (not exact and words in said):
                    return node
        time.sleep(1)
    picture("failed")
    sys.exit(f"“{words}” is not on screen. There is: {[n.get('text') for n in nodes() if n.get('text')]}")


def tap(words: str, exact: bool = True) -> None:
    left, top, right, bottom = map(int, re.findall(r"\d+", find(words, exact=exact).get("bounds")))
    shell(f"input tap {(left + right) // 2} {(top + bottom) // 2}")


def wait_for_focus() -> None:
    """Keys that come before the keyboard is ready are lost, which nobody types fast enough for."""
    for _ in range(20):
        if any(node.get("focused") == "true" and node.get("class") == "android.widget.EditText" for node in nodes()):
            return time.sleep(1)
        time.sleep(1)
    sys.exit("No field has the focus.")


def type_line(text: str) -> None:
    escaped = re.sub(r"([;>'\"&|])", r"\\\1", text).replace(" ", "%s")
    shell(f"input text {escaped}")
    shell("input keyevent KEYCODE_ENTER")


def wait_until(is_done: Callable[[], bool], problem: str) -> None:
    end = time.monotonic() + 20
    while not is_done():
        if time.monotonic() > end:
            picture("failed")
            sys.exit(problem)
        time.sleep(1)


def main() -> None:
    folder = tempfile.mkdtemp(prefix="skipper-")
    program = [str(programs / "skipper-server"), "--data-dir", folder]
    server = subprocess.Popen(
        [*program, "run", "--listen", "127.0.0.1:7420", "--fake-agent", str(programs / "skipper-fake-agent")],
        env={**os.environ, "SKIPPER_FAKE_DELAY_MS": "300"}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        adb("reverse", "tcp:7420", "tcp:7420")
        shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS")
        time.sleep(3)
        link = subprocess.run([*program, "pair"], check=True, capture_output=True, text=True).stdout.strip()
        shell(f"am start -W -a android.intent.action.VIEW -d '{link}' {APP}")
        find("Pair with 127.0.0.1:7420?")
        picture("pair")
        tap("Pair")
        find("Nothing yet", exact=False)

        # A chat, in the first folder that the server offers.
        tap("Chats")
        tap("New chat")
        tap("What should be done?")
        wait_for_focus()
        shell("input text 'count%s40'")
        find("count 40")
        shell("input keyevent KEYCODE_BACK")
        find("Start folder")
        tap("/", exact=False)
        tap("Fake agent")
        picture("new-chat")
        tap("Start")
        find("is working", exact=False)
        picture("chat")

        # The agent finishes while the user is somewhere else.
        shell("input keyevent KEYCODE_HOME")
        end = time.monotonic() + 60
        while APP not in shell("dumpsys notification --noredact | grep 'channel=finished' || true"):
            if time.monotonic() > end:
                picture("failed")
                sys.exit("There was no notification: " + shell("dumpsys notification --noredact | grep -A3 skipper || true"))
            time.sleep(1)
        shell("cmd statusbar expand-notifications")
        time.sleep(2)
        picture("notification")
        shell("cmd statusbar collapse")

        # A terminal. What is typed shows on the server's side, and Ctrl comes from the app's own key.
        shell(f"am start -W -n {APP}/skipper.app.MainActivity")
        tap("More")
        tap("Terminals")
        tap("New terminal")
        find("Escape")
        time.sleep(3)
        proof = Path(folder) / "typed"
        type_line(f"echo typed on a phone; echo yes > {proof}")
        wait_until(lambda: proof.exists(), "What was typed did not reach the shell.")
        type_line(f"sleep 600; rm {proof}")
        time.sleep(2)
        tap("Control")
        shell("input text c")
        time.sleep(2)
        type_line(f"echo again >> {proof}")
        wait_until(lambda: "again" in proof.read_text(), "Ctrl+C did not stop the command.")
        time.sleep(1)
        picture("terminal")
        type_line("true; exit")
        find("New terminal")
        print("The app paired, ran a chat, told that the agent was done, and used a terminal.")
    finally:
        print(shell("logcat -d -s AndroidRuntime:E skipper:V")[-6000:])
        server.terminate()


main()
