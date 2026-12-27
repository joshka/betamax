"""Generate a scrolling build log for scroll.tape."""

import time

print("Ready", flush=True)
input()
for start in range(0, 3000, 10):
    for n in range(start, start + 10):
        print(
            f"\033[2m{n:05}\033[0m \033[{31 + n % 6}mcompiling\033[0m "
            f"crate-{n * 7919 % 1000:03} v{n % 9}.{n % 7}.{n % 5} "
            f"(path/to/some/module_{n % 83}.rs)"
        )
    time.sleep(0.03)
print("Finished 3000 lines", flush=True)
input()
