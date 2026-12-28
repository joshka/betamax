"""Independent PTY event reporter; standard library only, no Betamax encoder imports."""

import base64
import os
import re
import sys
import time

from raw_terminal import on_resize, raw_mode


def write(text):
    # The resize handler writes too, so bypass sys.stdout's buffer: a signal arriving during a
    # buffered write raises "reentrant call inside BufferedWriter" and kills the fixture.
    os.write(sys.stdout.fileno(), text.encode())


def emit(message):
    write(message + "\r\n")


def resize():
    size = os.get_terminal_size()
    emit(f"resize {size.columns} {size.lines}")


def configure(mode):
    write("\x1b[?1000l\x1b[?1002l\x1b[?1003l")
    if mode != "0":
        write(f"\x1b[?{ {'1': 1000, '2': 1002, '3': 1003}[mode] }h")
    emit("mode " + mode)


def mouse(code, column, row, release=False):
    modifiers = "+".join(name for bit, name in [(4, "shift"), (8, "alt"), (16, "ctrl")] if code & bit) or "none"
    base = code & ~(4 | 8 | 16 | 32)
    if code & 64:
        action = ["up", "down", "left", "right"][base - 64]
        button = "wheel"
    else:
        action = "up" if release or base == 3 else "move" if code & 32 else "down"
        button = ["left", "middle", "right", "none"][base]
    emit(f"mouse {action} {button} {column} {row} {modifiers}")


with raw_mode():
    on_resize(resize)
    try:
        write("\x1b[?1006h\x1b[?1002h")
        emit("ready")
        resize()
        pending = b""
        while True:
            chunk = os.read(sys.stdin.fileno(), 4096)
            if not chunk:
                break
            pending += chunk
            while pending:
                if pending.startswith(b"\x1b[<"):
                    match = re.match(rb"\x1b\[<(\d+);(\d+);(\d+)([Mm])", pending)
                    if match is None:
                        break
                    code, column, row = (int(value) for value in match.groups()[:3])
                    mouse(code, column - 1, row - 1, match[4] == b"m")
                    pending = pending[match.end():]
                elif pending.startswith(b"\x1b[M"):
                    if len(pending) < 6:
                        break
                    code, column, row = pending[3:6]
                    mouse(code - 32, column - 33, row - 33)
                    pending = pending[6:]
                elif pending.startswith(b"\x1b]52;"):
                    clipboard = re.match(rb"\x1b\]52;c;([A-Za-z0-9+/=]*)\x07", pending)
                    if clipboard is None:
                        break
                    emit(f"clipboard [{base64.b64decode(clipboard[1]).decode()}]")
                    pending = pending[clipboard.end():]
                elif pending.startswith(b"\x1b"):
                    kitty = re.match(rb"\x1b\[(\d+)(?:;(\d+)(?::(\d))?)?u", pending)
                    if kitty is not None:
                        action = "release" if kitty[3] == b"3" else "code"
                        emit(f"key {action} {int(kitty[1])} modifiers {int(kitty[2] or 1)}")
                        pending = pending[kitty.end():]
                        if int(kitty[1]) == ord("q") and action == "code":
                            emit("bye")
                            sys.exit(0)
                        continue
                    keys = {b"\x1b[A": "up", b"\x1b[B": "down", b"\x1b[C": "right", b"\x1b[D": "left", b"\x1bOA": "application up"}
                    if len(pending) < 3:
                        break
                    sequence, pending = pending[:3], pending[3:]
                    emit("key " + keys.get(sequence, sequence.hex()))
                else:
                    key, pending = pending[:1], pending[1:]
                    if key == b"q":
                        emit("bye")
                        sys.exit(0)
                    elif key in (b"0", b"1", b"2", b"3"):
                        configure(key.decode())
                    elif key == b"h":
                        write("\x1b[2J\x1b[H\x1b[1;38;2;255;0;0mA界e\u0301\x1b[0m")
                    elif key == b"d":
                        write("\x1b[2J\x1b[HTRANSIENT\x1b[2J\x1b[HFINAL")
                    elif key == b"o":
                        emit("armed")
                        # Write without pausing so the PTY never goes quiet, even on a busy CI runner.
                        deadline = time.monotonic() + 6
                        while time.monotonic() < deadline:
                            write("\rbusy")
                    elif key == b"b":
                        write("armed\r\nFORBIDDEN\r\n")
                    elif key == b"x":
                        write("\x1b[?1006l")
                        emit("format x10")
                    elif key == b"a":
                        write("\x1b[?1h")
                        emit("cursor keys application")
                    elif key == b"n":
                        write("\x1b[?1l")
                        emit("cursor keys normal")
                    elif key == b"k":
                        write("\x1b[>1u")
                        emit("kitty on")
                    elif key == b"e":
                        write("\x1b[>3u")
                        emit("kitty events on")
                    elif key == b"E":
                        write("\x1b[>11u")
                        emit("kitty all on")
                    elif key == b"p":
                        write("\x1b[<9u")
                        emit("kitty popped")
                    elif key == b"K":
                        write("\x1b[<u")
                        emit("kitty off")
                    elif key == b"c":
                        write("\x1b]52;c;" + base64.b64encode(b"^").decode() + "\x07")
                        emit("copied")
                    elif key == b"r":
                        write("\x1b]52;c;?\x07")
                    elif key == b"s":
                        write("\x1b[?1006h")
                        emit("format sgr")
                    else:
                        emit("key " + key.hex())
    finally:
        write("\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l")
