"""Print the input a program receives before `q`. Windows only. Standard library only.

`vt` reads keys as escape sequences, and `keys` reads them as most Windows programs do.
"""

import msvcrt
import os
import sys

from raw_terminal import raw_mode


def show_input(read):
    print("ready:", end=" ", flush=True)
    received = ""
    # One read can return several keys, or part of one.
    while "q" not in received:
        received += read()
    print(received.encode("unicode_escape").decode(), "end", flush=True)


if sys.argv[1] == "vt":
    with raw_mode():
        show_input(lambda: os.read(0, 64).decode())
else:
    show_input(msvcrt.getwch)
