"""Raw terminal input for the other fixtures, on Unix and Windows. Standard library only."""

import contextlib
import os
import sys


if sys.platform == "win32":
    import ctypes
    import msvcrt
    import threading
    import time
    from ctypes import wintypes

    ENABLE_PROCESSED_OUTPUT = 0x1
    ENABLE_WRAP_AT_EOL_OUTPUT = 0x2
    ENABLE_VIRTUAL_TERMINAL_PROCESSING = 0x4
    DISABLE_NEWLINE_AUTO_RETURN = 0x8
    ENABLE_VIRTUAL_TERMINAL_INPUT = 0x200
    UTF_8 = 65001

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.GetConsoleMode.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
    kernel32.SetConsoleMode.argtypes = [wintypes.HANDLE, wintypes.DWORD]

    def _swap_mode(fd, mode):
        handle = msvcrt.get_osfhandle(fd)
        original = wintypes.DWORD()
        if not kernel32.GetConsoleMode(handle, ctypes.byref(original)):
            raise ctypes.WinError(ctypes.get_last_error())
        if not kernel32.SetConsoleMode(handle, mode):
            raise ctypes.WinError(ctypes.get_last_error())
        return original.value

    @contextlib.contextmanager
    def raw_mode():
        """Read keys as escape sequences, without echo, until the block ends."""
        kernel32.SetConsoleCP(UTF_8)
        kernel32.SetConsoleOutputCP(UTF_8)
        for fd in (0, 1):
            msvcrt.setmode(fd, os.O_BINARY)
        output = (
            ENABLE_PROCESSED_OUTPUT
            | ENABLE_WRAP_AT_EOL_OUTPUT
            | ENABLE_VIRTUAL_TERMINAL_PROCESSING
            | DISABLE_NEWLINE_AUTO_RETURN
        )
        original = [_swap_mode(0, ENABLE_VIRTUAL_TERMINAL_INPUT), _swap_mode(1, output)]
        try:
            yield
        finally:
            for fd, mode in enumerate(original):
                _swap_mode(fd, mode)

    def on_resize(callback):
        """Call `callback` whenever the size changes. Windows has no signal for it."""

        def watch():
            size = os.get_terminal_size()
            while True:
                time.sleep(0.005)
                if (new_size := os.get_terminal_size()) != size:
                    size = new_size
                    callback()

        threading.Thread(target=watch, daemon=True).start()

else:
    import signal
    import termios
    import tty

    @contextlib.contextmanager
    def raw_mode():
        """Read keys as escape sequences, without echo, until the block ends."""
        original = termios.tcgetattr(0)
        tty.setraw(0)
        try:
            yield
        finally:
            termios.tcsetattr(0, termios.TCSANOW, original)

    def on_resize(callback):
        """Call `callback` whenever the size changes."""
        signal.signal(signal.SIGWINCH, lambda _signum, _frame: callback())
