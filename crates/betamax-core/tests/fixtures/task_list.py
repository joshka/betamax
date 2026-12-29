"""Small full-screen task picker for the insta snapshot example: `j` moves the selection down."""

import os

from raw_terminal import raw_mode

TASKS = ["write tape", "run test", "review snapshot"]


def draw(selected):
    rows = ["\x1b[1;97;44mTasks\x1b[0m"]
    for index, task in enumerate(TASKS):
        rows.append(f"\x1b[1;32m> {task}\x1b[0m" if index == selected else f"  {task}")
    rows += ["", "\x1b[2mj move · q quit\x1b[0m"]
    os.write(1, ("\x1b[H\x1b[2J" + "\r\n".join(rows)).encode())


with raw_mode():
    # Alternate screen and hidden cursor, like most full-screen TUIs.
    os.write(1, b"\x1b[?1049h\x1b[?25l")
    selected = 0
    draw(selected)
    while (key := os.read(0, 1)) != b"q":
        if key == b"j":
            selected = min(selected + 1, len(TASKS) - 1)
        draw(selected)
