---
name: betamax
description: >-
  Load before changing what a terminal program (TUI or CLI) shows or how it responds to input,
  however small: features, restyling, messages, wrapping, flicker, color, keys, mouse, resizing.
  Captures the real screen before and after so you can check it and the user can see it while you
  work, even if nobody asks for screenshots. Also use for terminal demos, README GIFs, PR images, TUI
  regression tests, and Betamax or VHS .tape files. Not for refactors with no visible effect, or
  for web and desktop GUIs.
license: MIT OR Apache-2.0
---

# Betamax

`betamax run x.tape` runs a script of keystrokes in a real terminal and captures what the program
draws. Use it to look at the interface you are changing, and to let the user look too: they can't
see your terminal, and a description of a UI is a poor substitute for the UI.

If you know [VHS](https://github.com/charmbracelet/vhs), you know most of the tape format: `Type`,
key names, `Sleep`, `Wait`, `Hide`/`Show`, `Set`, `Screenshot`, and `Output` carry over, and most VHS
tapes run unchanged. What differs:

- Run with `betamax run x.tape`. There is no `record`, `serve`, or `publish`.
- Tapes can test: assertions, `State` JSON, mouse input, and `Resize` have no VHS equivalent.
- `Set Columns` and `Set Rows` size the terminal in cells. Prefer them to pixel `Width`/`Height`.
- `Output x.png` is one image of the final frame, not a directory of frames.
- GIF, PNG, and WebP need no ffmpeg, ttyd, or browser. Only MP4 and WebM need ffmpeg.
- The default look has a window frame and margin. `Set Preset Bare` removes them.
- `Wait` takes plain text in quotes as well as a `/regex/`.

## Check the CLI first

Run `betamax --version` before building a tape. Use a current release. Check the tape with
`betamax validate` if you are unsure whether the installed version supports a command.

If the CLI is missing or needs an update, use the project's install method if it has one.
Otherwise, choose a prebuilt install that fits the environment:

- Homebrew: `brew install joshka/tap/betamax`
- mise: `mise use -g packslip:joshka/betamax`
- With the separate `cargo-binstall` tool already installed: `cargo binstall betamax`
- With no package manager: unpack the matching archive from [GitHub Releases][releases].
  On Windows, keep the archive's files together so Betamax can use the bundled console host.

If Cargo reports `no such command: binstall`, use a different prebuilt method or get the
installer from the [cargo-binstall installation guide][binstall]. It offers prebuilt installers
that avoid compiling `cargo-binstall` on an older Rust toolchain. Use
`cargo install betamax --locked` when building from source fits the environment. See the
[install guide][install] for details. If installation needs user action, explain what is missing
and give the matching command.

[binstall]: https://github.com/cargo-bins/cargo-binstall#installation
[install]: https://www.joshka.net/betamax/quick-start/#install
[releases]: https://github.com/joshka/betamax/releases/latest

## Show the user as you go

When a change is visible on screen or affects terminal input, give the user pictures of it during
the work:

1. **Before editing**, write a tape that reaches the screen you are about to change, and send the
   user that picture with a line on what you plan to do to it. Send it before the first edit: this
   is when a misunderstanding is cheapest to fix, and in the final reply it is too late.
2. **After each visible step**, rerun the tape, open the PNG yourself, and send it with one line on
   what changed or what still looks wrong.
3. **In the final reply**, show the result: before and after PNGs for a layout change, a GIF for
   anything that moves or responds to input.

An update is a message with the picture embedded in it, sent between tool calls. "I'll capture the
current screen first" is not an update, because the user still can't see anything. Opening the PNG
with your own file tool shows it only to you, so "Here's the current screen" needs the image line
too:

```markdown
This is the list today. I'll put the filter prompt under the count, so rows don't move.

![Chores before the change](/tmp/chores-k3Fq/01-before.png)
```

Embed by absolute path. Many hosts render that inline, and in a plain terminal the path is still
there to open. If the host has a tool for messaging the user mid-task, use it for these.

Give every capture a new name (`01-before.png`, `02-filter.png`). Hosts load images from disk, so
overwriting a file silently changes the picture in messages you already sent. Keep captures in a
new directory from `mktemp -d`, not a fixed name in `/tmp` that another agent may be using, unless
they are meant to be committed.

| Format | Use it for                                                                         |
| ------ | ---------------------------------------------------------------------------------- |
| PNG    | One state. The only format you can check yourself: open it and look.               |
| GIF    | Interaction, 3–10 s. Loops and plays inline almost everywhere.                     |
| MP4    | Longer than about 20 s, or when the user wants to pause and scrub. Needs `ffmpeg`. |

You can't watch a GIF, so put `Screenshot` commands at its key moments and open those.

## Tape to start from

```tape
Output /tmp/chores-k3Fq/02-filter.gif
Set Columns 80
Set Rows 24
Set Padding 16

Hide
Type "./chores"
Enter
Wait+Screen "5 chores"
Show
Sleep 1s

Type "/"
Type@150ms "fence"
Wait+Screen "1 match"
Screenshot /tmp/chores-k3Fq/02-filter.png
Sleep 2s
```

- Keep `Padding`: without it, text touches the window edge.
- If the program needs building, build first, then run the tape. A failed build
  inside a tape waits out the whole timeout.
- `Hide` … `Show` keeps the launch command out, so the recording opens on the app. Don't quit the
  program at the end: Betamax stops it, and the recording loops from the app, not an empty prompt.
- The shell starts in the directory where you run `betamax`, not the tape's directory.
- Pace recordings for a viewer: `Sleep` 0.5–1 s after each action and 2 s on the last frame. Use
  `Wait+Screen`, never `Sleep`, to wait for the program.
- Recordings show the mouse pointer and clicks. Glide to the target with
  `MouseMove 14 7 duration: 600ms`, then `MouseClick`, so viewers can follow. `Screenshot` leaves the
  pointer out; `Screenshot+Mouse x.png` includes it.

Some options to consider, depending on the app:

- `Set LineHeight 1.2` if a dense layout of panels and charts looks cramped. The default is 1.
- A second capture at a smaller size, if the layout adapts. Labels may be hidden there, so wait on
  text that size still shows.
- `Env COLORTERM ""` to see the fallback palette, if the app checks for truecolor. An app that asks
  the terminal instead still uses truecolor, so turn it off in the app. For Neovim, that is
  `nvim --cmd 'set notermguicolors'`.
- Looking in the PNG for clipped labels, faint marks, or missing key hints. Text waits can pass
  with all of these.

## Images for a README, PR, or release

People see these scaled down, on a page they are skimming. The points below are taste, not rules,
and the user's own style comes first.

- **Width:** aim for 800–1200 px. GitHub shrinks anything wider, and the text with it. At the default
  font, 80 columns is about 1140 px.
- **Font size:** text should look about as big as the README's own. The default of 22 is close at
  that width. If the app needs more columns, show part of it or fewer panes before shrinking text.
- **Color:** prefer a dark theme with good contrast, unless the app or its page is light. Dim text and
  thin separators are the first things to vanish when scaled.
- **Whitespace:** keep the app large in the frame. Choose `Set Rows` to fit the content, so half the
  image isn't empty, and use realistic data.
- **Focus:** one strong view beats every feature. Someone should see what the app is for within a
  second or two, so skip launch commands, loading, and splash screens.
- **Motion:** use a GIF only when motion explains something. Change one thing at a time, and hold each
  important state for about 2 s.
- **Storage:** attach media to the PR or release (`gh pr create --attach x.gif`) rather than committing
  it, unless the repository already keeps images.

In your reply, name the one or two choices that matter most, so the user can overrule them: "I kept
it to 80 columns so the text stays readable on GitHub. The dim borders may still be hard to see."

## Testing, mouse, and other commands

`betamax new x.tape` writes a tape that lists every command and setting, and won't replace an
existing one. These need more explanation:

```tape
Env TZ "UTC"
AssertText "3 done"
AssertText@3s "saved"
AssertAbsent "loading"
AssertAbsent@500ms "error"
AssertCells 2 4 '["[","x","]"]'
AssertStyle 2 4 3 '{"fg":"#52aa60","bold":true}'
MouseClick 2 5
MouseScroll Down 3
Resize 40 16
Caption "Filtering"
Source "setup.tape"
AssertExit 0
```

- `Env` goes at the top, with `Set` and `Output`.
- Positions are zero-based `column row`: `AssertCells` takes one string per cell, and `AssertStyle`
  takes a width before the style. `Resize` takes `columns rows` and resizes the running
  program and its window; add `duration: 800ms` to do it gradually.
- Assertions retry until they hold or `WaitTimeout` (15 s) passes, so they need no `Wait` first.
  `AssertText@3s` gives up sooner. `AssertAbsent@500ms` instead requires the text to stay away for
  that long.
- `AssertExit` checks the program the tape started, which is the shell unless you use
  `Set Shell "./chores"` or `Type "exec ./chores"`. Send the quit key first.
- `Caption` labels the images. Without `Set Rows`, it takes rows away from the program.

`State x.json` saves the text and styles to copy into `AssertCells` and `AssertStyle`; count columns
from the row text. `AssertStyle` compares every attribute, so an omitted `bold` means not bold. The
theme decides what ANSI colors such as green look like, so add `Set Theme` when you assert them.

Full reference: <https://www.joshka.net/betamax/reference/tape-reference/>

## Pitfalls

- **Wait for what the input changes.** Text that was already on screen matches at once and proves
  nothing. The command you typed is on screen too.
- **Bare `Wait` reads only the cursor's line.** Use `Wait+Screen` for a TUI, and `Wait+Prompt` for a
  shell command to finish.
- **A failed run leaves the previous outputs in place**, so an old GIF can look like a new one.
  Check the exit status before showing anything. The error lists the files that show an earlier run.
- **Read the failure bundle first.** The error prints its path. `report.txt` there has the failed
  line and the screen at that moment, which is often a crash or a rejected flag. Fix that cause
  rather than loosening the wait.

## Quick facts

Running:

- `betamax validate '*.tape'` checks syntax and settings without running. `betamax run -q` hides
  progress.
- `--failure-dir DIR` moves failure bundles out of `target/betamax-failures/`.
- Waits, assertions, and input to a program that stops reading fail after `WaitTimeout`. A tape has
  no overall limit.
- Errors and warnings start with a code, such as `wait-timeout`, and a link to its explanation and fix.
  Read warnings even when the run succeeds: a click the program ignored is only a warning.
- `Output`, `Screenshot`, and `State` paths start from where you run `betamax`. Tapes have no
  variables, so write each path out.

Environment:

- The program sees a normal color terminal: `CI`, `FORCE_COLOR`, `NO_COLOR`, and agent variables are
  removed. To test CI behavior, use `Env CI true`. Everything else is inherited, including `PAGER`,
  `EDITOR`, `HOME`, and credentials.
- If a program reads config or history, or could change the user's real files, give it an empty home:
  `Env HOME "/tmp/chores-k3Fq/home"`. `Env` values are literal, so `~` and `$HOME` don't expand.

Input and waiting:

- Don't wait on text that changes by itself, such as clocks, counters, and spinners.
- Regex flags go inside the pattern: `/(?m)^ready$/`, not `/^ready$/m`.
- If the program exits early, later captures show the shell or nothing.

Reading results:

- `State` JSON has `viewport_text`, `scrollback_text`, `cursor`, and styles. Check it before calling
  a glyph wrong: the font draws `━` much like `─`, and a missing glyph shows as a box.
- A cursor hiding a cell or a column changing width passes text assertions. Only the PNG shows it.
- Captures take the screen as it is, even half drawn, so wait first. Flicker in a GIF comes
  from the program, not from Betamax.
- Frame counts vary between runs. Compare screenshots, not frame numbers.
- Zoom in: `ffmpeg -i x.png -vf 'crop=W:H:X:Y,scale=iw*3:-1:flags=neighbor' zoom.png`. Pull a still
  from a video: `ffmpeg -ss 14 -i x.mp4 -frames:v 1 still.png`.
- To compare two versions of a program, run the same tape against both builds.
- For sharper text, `Set FontSize 44` (the default is 22) with `Set Columns` and `Set Rows` keeps the
  same grid. Margins and window decorations don't grow with it.
- An inline image (kitty, sixel, iTerm2) that looks small is usually drawn at its own pixel size.
  Have the program ask for a size in cells.
- `Copy` text answers a program's OSC 52 clipboard reads. After a program copies with OSC 52,
  `Paste` types that text, which tests a copy key.

## Regression tapes

Waits and assertions fail the run, so a tape needs no `Output` to be a test. Assert the selected
row, the counts, and the marks, not only a status message. Then break the program on purpose and
confirm the tape fails.
