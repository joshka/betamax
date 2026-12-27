# Measuring capture performance

Use a live recording for changes to capture, frame storage, decoration or encoding. A terminal
replay can check the renderer but skips parts of that path. Use `mise run bench` to isolate
render cost and `mise run timing-test` for release-mode typing and mouse timing.

## Start with correctness

Build each revision with `mise exec -- cargo build --locked --release -p betamax`. Save both
executables and record their commit IDs. Run from the same checkout with the same fonts, shell,
fixture programs and environment. Give each run a fresh output directory or move the results
before the next invocation.

```sh
python3 scripts/check-feature-gallery.py --render "$binary"
```

The eight tapes in `examples/features` check input, Unicode, layout, overlays, hidden setup,
scrollback and inline images. Compare the PNGs and state JSON in `target/features`. Repeat with
GIF outputs removed from copies of the tapes to cover still-only capture. Set
`BETAMAX_FEATURE_ROOT` to the absolute repository root when running those copies directly.
Keep a mixed GIF and PNG case with hidden cleanup to check that the last visible animation
frame can differ from the final terminal state.

For exact pixel checks, disable cursor blinking and let transient overlays expire. A two-second
hold clears the default 1.5-second keyboard overlay. Keep the shorter transition test as well.
For stable GIF scenes, compare decoded frames in order and inspect delays separately.

```sh
ffmpeg -v error -i recording.gif -fps_mode passthrough -f framemd5 -
ffprobe -v error -show_entries stream=nb_frames,duration recording.gif
```

The last column of each frame row is the pixel hash. Live applications can produce different
frames on successive runs of the same binary. Check representative decoded frames, final state,
duration and frame count together. Check loop offsets, title holds and cursor timing when changing
frame ordering.

## Exercise the capture pipeline

Start with a scrolling log. It produces 3,000 lines in bursts over about nine seconds and holds
the last screen still. The tape writes a GIF and a PNG under `target/performance`.

```sh
mkdir -p target/performance
BETAMAX_ENCODE=during /usr/bin/time -l "$binary" run -q examples/performance/scroll.tape
```

On Linux use GNU time with `-v`. On macOS maximum resident set size is in bytes, on Linux in
KiB. Record elapsed time, user plus system CPU, peak RSS, GIF frame count and duration. Elapsed
time includes scripted waits and encoding. Repeat with `BETAMAX_ENCODE=after` to compress during
capture and decorate at the end. The default chooses based on available CPUs and other active
workers. Force the mode for comparisons.

In `during` mode up to four raw frames can wait for the decoration worker. When the queue fills,
capture compresses the overflow frame and leaves its decoration until the end. This trades some
capture CPU and end-of-run work for bounded raw storage. Four queued frames cost about 15 MiB at
1200 × 800 RGBA and about 127 MiB at 3840 × 2160. The worker and capture loop also hold pixels.

For a longer test, build Ratatui's examples once from the same revision and launch the binaries
directly from copies of their tapes. Hide startup, allow two seconds to settle, then show the
application. Keep output settings identical across builds.

- Run Canvas at 1200 × 800 with font size 12 for 30 visible seconds to expose a growing backlog.
- Run colors-rgb at 1200 × 1200 and 60 fps for 10 seconds for full-screen redraws.
- Run Flex through its roughly 51-second interaction sequence for a quieter comparison.

For changes to color or image handling, include 120 synchronized truecolor redraws at 50 ms
intervals (at least six seconds) or 12 Kitty images interleaved with scrolling text over six
seconds. Wait for a completion marker so a slow machine still runs the whole scene.

## Compare like with like

Warm up both builds, then run one recording at a time in adjacent pairs. Reverse the order each
round. Start with four measured pairs for short scenes. Use one pair of long recordings to screen
for large effects and repeat before drawing conclusions about small differences. Save individual
results, host load and medians. A lower CPU time with fewer captured frames needs investigation.

For queue changes, measure the high-water count and sum of pixel buffer capacities between send
and receive in a separate instrumented build. Exclude the frame being decorated. Compare with
process RSS, which also includes rendering, compression and encoding. `BETAMAX_FRAME_MEMORY`
limits compressed strips, not raw pixels or total RSS. Use a small budget to exercise spilling
and check that the output still decodes.
