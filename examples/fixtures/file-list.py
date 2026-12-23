"""A small mouse-driven file list for mouse-pointer.tape; standard library only.

Click selects a row, dragging moves it, the wheel scrolls, and right-click opens a menu. `q` quits.
"""

import os
import re
import sys
import termios
import tty

NAMES = """README.md Cargo.toml build.rs src/main.rs src/app.rs src/events.rs src/theme.rs
src/widgets.rs tests/click.rs tests/drag.rs docs/guide.md docs/keys.md LICENSE""".split()
MENU = [" Open ", " Rename ", " Delete "]
TOP, ROWS = 2, 8
EVENT = re.compile(rb"\x1b\[<(\d+);(\d+);(\d+)([Mm])")

files, first, selected, held, menu, status = NAMES[:], 0, 0, None, None, "ready"


def draw():
    lines = [f"\x1b[1m Files\x1b[0m  {len(files)} items", ""]
    for index in range(first, first + ROWS):
        style = "\x1b[7m" if index == selected else ""
        lines.append(f"{style} {index + 1:>2}  {files[index]:<36}\x1b[0m")
    lines += ["", f" \x1b[2m{status}\x1b[0m"]
    screen = "\x1b[H" + "".join(f"\x1b[2K{line}\r\n" for line in lines)
    if menu:
        column, row = menu
        for offset, item in enumerate(MENU):
            screen += f"\x1b[{row + offset + 1};{column + 1}H\x1b[97;44m{item:<10}\x1b[0m"
    os.write(1, screen.encode())


def mouse(code, column, row, release):
    global first, selected, held, menu, status
    index = first + max(0, min(row - TOP, ROWS - 1))
    button = code & 3
    if code & 64:
        step = 1 if button else -1
        first = max(0, min(first + step, len(files) - ROWS))
        status = f"showing {first + 1} to {first + ROWS}"
    elif release:
        if held is not None:
            status = f"selected {files[selected]}"
        held = None
    elif code & 32:
        if held is not None and index != held:
            files.insert(index, files.pop(held))
            held = selected = index
    elif button == 2:
        selected, menu, status = index, (column + 1, row + 1), f"menu for {files[index]}"
    else:
        selected, held, menu = index, index, None


saved = termios.tcgetattr(0)
tty.setraw(0)
os.write(1, b"\x1b[?1049h\x1b[?25l\x1b[?1002h\x1b[?1006h")
try:
    pending = b""
    draw()
    while b"q" not in pending:
        pending += os.read(0, 4096)
        while match := EVENT.search(pending):
            code, column, row = (int(value) for value in match.groups()[:3])
            mouse(code, column - 1, row - 1, match[4] == b"m")
            pending = pending[match.end():]
        draw()
finally:
    os.write(1, b"\x1b[?1002l\x1b[?1006l\x1b[?25h\x1b[?1049l")
    termios.tcsetattr(0, termios.TCSADRAIN, saved)
    sys.exit()
