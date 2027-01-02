# Changelog

Betamax has one product changelog covering the CLI and core library. Historical entries use CLI
versions and identify the core version shipped in the release lockfile.

## [Unreleased]

## [0.7.2](https://github.com/joshka/betamax/compare/betamax-v0.7.1...betamax-v0.7.2) - 2027-01-02

### Added

- support backtick-quoted strings in tapes ([#443](https://github.com/joshka/betamax/pull/443))

### Fixed

- recognize an empty prompt after a resize on Windows ([#463](https://github.com/joshka/betamax/pull/463))

## [0.7.1](https://github.com/joshka/betamax/compare/betamax-v0.7.0...betamax-v0.7.1) - 2026-12-31

### Fixed

- keep Windows from holding typed input ([#447](https://github.com/joshka/betamax/pull/447))

## [0.7.0](https://github.com/joshka/betamax/compare/betamax-v0.6.1...betamax-v0.7.0) - 2026-12-29

Betamax now runs on Windows. Tapes start in `cmd` unless they set another shell, and PowerShell and Git for Windows' bash work too.

- **Install on Windows:** download the Windows x64 archive below, unpack it, and keep its files together. `cargo binstall betamax` also works, but it uses the console host built into Windows, which [has a few limits](https://www.joshka.net/betamax/reference/tape-reference/#shells-on-windows).
- **`Wait+Prompt` in more shells:** it now works in `cmd`, `powershell` and `pwsh`.
- **Less CPU work:** scrolling PNG recordings and short GIFs take less processor time to make.

Tapes that use `Set Shell "pwsh"` on macOS or Linux can look different after upgrading; see the [upgrade notes](https://www.joshka.net/betamax/reference/upgrade-notes/).

### Breaking changes

- run tapes on Windows ([#438](https://github.com/joshka/betamax/pull/438))

### Performance

- avoid packing still captures and cloning animation frames ([#425](https://github.com/joshka/betamax/pull/425))
- bound raw frames waiting for decoration ([#434](https://github.com/joshka/betamax/pull/434))

## [0.6.1](https://github.com/joshka/betamax/compare/betamax-v0.6.0...betamax-v0.6.1) - 2026-12-28

### Fixed

- make room for the border and corners when a tape sets `Margin 0` ([#437](https://github.com/joshka/betamax/pull/437))

### Other

- update Cargo.toml dependencies
- compile on Windows and check it in CI ([#426](https://github.com/joshka/betamax/pull/426))
- time the synchronized update hold directly ([#431](https://github.com/joshka/betamax/pull/431))

## [0.6.0](https://github.com/joshka/betamax/compare/betamax-v0.5.0...betamax-v0.6.0) - 2026-12-26

### Added

- [**breaking**] draw ligatures with `Set Ligatures true` ([#429](https://github.com/joshka/betamax/pull/429))
- [**breaking**] add `Wait+Prompt` to wait for a shell command to finish ([#418](https://github.com/joshka/betamax/pull/418))
- [**breaking**] replace libghostty with a pure-Rust terminal engine ([#407](https://github.com/joshka/betamax/pull/407))
- let a tape name the oldest Betamax that can run it ([#403](https://github.com/joshka/betamax/pull/403))
- [**breaking**] resize the window with `Resize`, at once or gradually ([#402](https://github.com/joshka/betamax/pull/402))
- add `Set GifDither On` for smoother GIF gradients ([#398](https://github.com/joshka/betamax/pull/398))
- wait for the first prompt before typing ([#419](https://github.com/joshka/betamax/pull/419))
- list unsupported escape sequences in failure reports ([#411](https://github.com/joshka/betamax/pull/411))
- send key releases and encode typed text for the kitty protocol ([#416](https://github.com/joshka/betamax/pull/416))
- share the clipboard between tapes and programs ([#415](https://github.com/joshka/betamax/pull/415))
- play animated kitty images ([#414](https://github.com/joshka/betamax/pull/414))
- draw styled and colored underlines and overline ([#410](https://github.com/joshka/betamax/pull/410))
- warn when a GIF loses visible color ([#400](https://github.com/joshka/betamax/pull/400))

### Fixed

- [**breaking**] show the character under a block cursor ([#428](https://github.com/joshka/betamax/pull/428))
- draw overlapping inline images in z-index order ([#413](https://github.com/joshka/betamax/pull/413))
- encode keys for the modes the program turned on ([#409](https://github.com/joshka/betamax/pull/409))
- record the frame each synchronized update leaves on screen ([#412](https://github.com/joshka/betamax/pull/412))
- keep glyph edges intact when repainting changed rows ([#406](https://github.com/joshka/betamax/pull/406))
- extend a background the program sets to the window edge ([#405](https://github.com/joshka/betamax/pull/405))
- show colors a program sets for the terminal ([#404](https://github.com/joshka/betamax/pull/404))
- keep following new output after reading `State` ([#401](https://github.com/joshka/betamax/pull/401))

### Other

- update qwertty-term-sprite to 0.5.0 and name the new engine in the docs ([#408](https://github.com/joshka/betamax/pull/408))
- stop the kitty animation test depending on sleep length ([#421](https://github.com/joshka/betamax/pull/421))

## [0.5.0](https://github.com/joshka/betamax/compare/betamax-v0.4.3...betamax-v0.5.0) - 2026-12-23

### Added

- [**breaking**] show progress while building the GIF palette ([#380](https://github.com/joshka/betamax/pull/380))
- check settings in `betamax validate` and name the line of a bad one ([#379](https://github.com/joshka/betamax/pull/379))
- give output and command-line errors a code to look up in the docs ([#377](https://github.com/joshka/betamax/pull/377))
- give tape and settings errors a code to look up in the docs ([#375](https://github.com/joshka/betamax/pull/375))
- add shell completions and man pages ([#372](https://github.com/joshka/betamax/pull/372))
- run a tape with `betamax <file>.tape` ([#371](https://github.com/joshka/betamax/pull/371))
- move recorded frames to a temporary file past a memory budget ([#370](https://github.com/joshka/betamax/pull/370))
- give each warning a code to look up in the docs ([#367](https://github.com/joshka/betamax/pull/367))
- name the running version in errors, failure reports, and progress ([#361](https://github.com/joshka/betamax/pull/361))
- [**breaking**] keep an existing tape in betamax new unless --force is set ([#352](https://github.com/joshka/betamax/pull/352))
- [**breaking**] remove CI and agent variables from the tape environment ([#350](https://github.com/joshka/betamax/pull/350))
- add AssertExit to check a program's exit status ([#351](https://github.com/joshka/betamax/pull/351))
- [**breaking**] show the mouse pointer and clicks in recordings ([#353](https://github.com/joshka/betamax/pull/353))
- add MouseClick to click a cell in one command ([#347](https://github.com/joshka/betamax/pull/347))
- [**breaking**] let every assertion take @duration ([#344](https://github.com/joshka/betamax/pull/344))
- warn when mouse input is ignored because reporting is off ([#342](https://github.com/joshka/betamax/pull/342))
- give errors from running a tape a code to look up in the docs ([#369](https://github.com/joshka/betamax/pull/369))
- warn when betamax-core is built without optimizations ([#364](https://github.com/joshka/betamax/pull/364))

### Fixed

- stop warning when a program sets a terminal mode Betamax lacks ([#362](https://github.com/joshka/betamax/pull/362))
- quote the output path in betamax new tapes ([#359](https://github.com/joshka/betamax/pull/359))
- remove leftover frames when a shorter run replaces a frame directory ([#360](https://github.com/joshka/betamax/pull/360))
- leave padding out of the pixel size reported to programs ([#358](https://github.com/joshka/betamax/pull/358))
- keep the earlier output when writing its replacement fails ([#355](https://github.com/joshka/betamax/pull/355))
- answer the light/dark background query from the theme ([#356](https://github.com/joshka/betamax/pull/356))
- fail when a program stops reading input instead of hanging ([#346](https://github.com/joshka/betamax/pull/346))
- default tapes to a UTF-8 locale when none is set ([#349](https://github.com/joshka/betamax/pull/349))
- let Wait+Screen regexes ignore row padding ([#345](https://github.com/joshka/betamax/pull/345))
- explain where wait regex flags go ([#343](https://github.com/joshka/betamax/pull/343))
- run relative Set Shell paths without a PATH search ([#340](https://github.com/joshka/betamax/pull/340))

### Other

- write animated outputs at the same time ([#378](https://github.com/joshka/betamax/pull/378))
- describe Homebrew completions and man pages ([#374](https://github.com/joshka/betamax/pull/374))
- decorate recorded frames on a background thread while the tape runs ([#373](https://github.com/joshka/betamax/pull/373))
- keep recorded frames compressed until each output reads them ([#368](https://github.com/joshka/betamax/pull/368))
- read frames for every animated output through one trait ([#366](https://github.com/joshka/betamax/pull/366))
- keep no frames for runs without an animated output ([#365](https://github.com/joshka/betamax/pull/365))
- List the outputs a failed run did not write ([#341](https://github.com/joshka/betamax/pull/341))

## [0.4.3](https://github.com/joshka/betamax/compare/betamax-v0.4.2...betamax-v0.4.3) - 2026-12-23

### Fixed

- list every command and setting in `betamax new` tapes ([#338](https://github.com/joshka/betamax/pull/338))

## [0.4.2](https://github.com/joshka/betamax/compare/betamax-v0.4.1...betamax-v0.4.2) - 2026-12-06

### Other

- update Cargo.toml dependencies
- load fonts once per run for the keyboard overlay, not once per frame ([#327](https://github.com/joshka/betamax/pull/327))

## [0.4.1](https://github.com/joshka/betamax/compare/betamax-v0.4.0...betamax-v0.4.1) - 2026-11-23

### Added

- accept a string directly after its command ([#314](https://github.com/joshka/betamax/pull/314))
- accept a space before a command's @duration ([#313](https://github.com/joshka/betamax/pull/313))
- accept unquoted theme JSON in Set Theme ([#315](https://github.com/joshka/betamax/pull/315))

### Fixed

- hide libghostty-vt info logs by default ([#318](https://github.com/joshka/betamax/pull/318))
- report every failed tape in betamax validate ([#316](https://github.com/joshka/betamax/pull/316))
- draw VS16 emoji in color ([#317](https://github.com/joshka/betamax/pull/317))

## [0.4.0](https://github.com/joshka/betamax/compare/betamax-v0.3.1...betamax-v0.4.0) - 2026-11-19

### Added

- [**breaking**] glide MouseMove to its target over a duration ([#307](https://github.com/joshka/betamax/pull/307))
- [**breaking**] let mouse commands override their delay with @duration ([#306](https://github.com/joshka/betamax/pull/306))

### Fixed

- keep paced commands on the tape's schedule so short mouse moves don't run long ([#300](https://github.com/joshka/betamax/pull/300))
- start tapes when the shell leaves canonical mode instead of after quiet output ([#291](https://github.com/joshka/betamax/pull/291))
- stop reading for 20 ms after Sleep and other paced commands ([#289](https://github.com/joshka/betamax/pull/289))
- apply queued output at title boundaries instead of failing when it is busy ([#288](https://github.com/joshka/betamax/pull/288))
- stop waiting for quiet shell startup output after WaitTimeout ([#287](https://github.com/joshka/betamax/pull/287))
- hold recordings during synchronized updates instead of waiting for quiet output ([#285](https://github.com/joshka/betamax/pull/285))

### Other

- fix two macOS CI races in terminal input checks ([#309](https://github.com/joshka/betamax/pull/309))
- *(deps)* bump the rust group across 1 directory with 2 updates ([#305](https://github.com/joshka/betamax/pull/305))
- repaint only the rows libghostty-vt marks dirty ([#304](https://github.com/joshka/betamax/pull/304))
- reuse shaped glyphs per grapheme instead of shaping every cell each frame ([#303](https://github.com/joshka/betamax/pull/303))
- resolve the font family once per session instead of for every cell ([#302](https://github.com/joshka/betamax/pull/302))
- give typed keys time to echo in the text output golden test ([#297](https://github.com/joshka/betamax/pull/297))
- widen timing margins in two tests that flake on macOS CI ([#290](https://github.com/joshka/betamax/pull/290))

## [0.3.1](https://github.com/joshka/betamax/compare/betamax-v0.3.0...betamax-v0.3.1) - 2026-11-12

### Added

- set per-side margins with CSS shorthand ([#264](https://github.com/joshka/betamax/pull/264))

### Fixed

- pass assertions on the first matching frame instead of waiting for quiet ([#281](https://github.com/joshka/betamax/pull/281))
- capture checkpoints and the final frame without waiting for quiet ([#276](https://github.com/joshka/betamax/pull/276))
- satisfy beta clippy new_instead_of_clear in keyboard overlay chips ([#278](https://github.com/joshka/betamax/pull/278))
- reject malformed MarginFill values ([#266](https://github.com/joshka/betamax/pull/266))

### Other

- Fix the README asset refresh and the starter tape ([#262](https://github.com/joshka/betamax/pull/262))
- switch Markdown linting to rumdl ([#279](https://github.com/joshka/betamax/pull/279))

## [0.3.0](https://github.com/joshka/betamax/compare/betamax-v0.2.2...betamax-v0.3.0) - 2026-10-23

### Other

- Explain that betamax run --publish is unsupported ([#260](https://github.com/joshka/betamax/pull/260))
- Make Runner silent by default and remove RunOptions ([#258](https://github.com/joshka/betamax/pull/258))
- Add a btop example to the homepage, README, and Examples ([#250](https://github.com/joshka/betamax/pull/250))
- Save a failure report with the screenshot when a tape fails ([#252](https://github.com/joshka/betamax/pull/252))
- Clean up docs duplication and list every example ([#246](https://github.com/joshka/betamax/pull/246))
- Split README roles and fix docs site navigation ([#244](https://github.com/joshka/betamax/pull/244))
- Record real time while typing and cap GIF at 50 FPS ([#251](https://github.com/joshka/betamax/pull/251))
- Treat quoted words as text, never commands ([#259](https://github.com/joshka/betamax/pull/259))
- Add an insta terminal-state snapshot example ([#247](https://github.com/joshka/betamax/pull/247))
- Read wait regexes as written ([#257](https://github.com/joshka/betamax/pull/257))
- Update wait pattern tests for Runner::new() ([#261](https://github.com/joshka/betamax/pull/261))
- Add lossy WebP and store only changed regions in lossless WebP ([#254](https://github.com/joshka/betamax/pull/254))
- Keep + in wait regexes from becoming key presses ([#255](https://github.com/joshka/betamax/pull/255))
- Add styled viewport rows for readable state snapshots ([#256](https://github.com/joshka/betamax/pull/256))

## [0.2.2](https://github.com/joshka/betamax/compare/betamax-v0.2.1...betamax-v0.2.2) - 2026-10-23

### Other

- Keep up with and never split rapid kitty image replacements ([#242](https://github.com/joshka/betamax/pull/242))
- Answer OSC 4, 10, 11, and 12 colour queries with the theme ([#241](https://github.com/joshka/betamax/pull/241))
- Store only changed pixels in GIF frames ([#238](https://github.com/joshka/betamax/pull/238))
- Bundle JetBrains Mono as the default font ([#237](https://github.com/joshka/betamax/pull/237))

## [0.2.1](https://github.com/joshka/betamax/compare/betamax-v0.2.0...betamax-v0.2.1) - 2026-10-23

### Other

- Warn instead of failing on VHS ordering quirks ([#235](https://github.com/joshka/betamax/pull/235))
- Support VHS Source command ([#233](https://github.com/joshka/betamax/pull/233))
- Support VHS Set Rows and Set Columns ([#228](https://github.com/joshka/betamax/pull/228))
- Support VHS ScrollUp and ScrollDown ([#226](https://github.com/joshka/betamax/pull/226))
- Allow an image as MarginFill ([#225](https://github.com/joshka/betamax/pull/225))
- Render kitty, sixel, and iTerm2 inline images ([#236](https://github.com/joshka/betamax/pull/236))
- Support .txt and .ascii outputs ([#234](https://github.com/joshka/betamax/pull/234))
- Read bare LoopOffset as a percentage like VHS ([#232](https://github.com/joshka/betamax/pull/232))
- Default to bash when a tape has no Set Shell ([#231](https://github.com/joshka/betamax/pull/231))
- Accept bare TypingSpeed numbers as seconds ([#230](https://github.com/joshka/betamax/pull/230))
- Resolve VHS theme names ([#229](https://github.com/joshka/betamax/pull/229))

## [0.2.0](https://github.com/joshka/betamax/compare/betamax-v0.1.22...betamax-v0.2.0) - 2026-10-19

### Other

- Support transparent and alpha margin fills ([#207](https://github.com/joshka/betamax/pull/207))
- Add presentation presets and framed defaults ([#206](https://github.com/joshka/betamax/pull/206))
- Highlight tape examples in the docs site ([#187](https://github.com/joshka/betamax/pull/187))
- Back GIF captions with a plate over transparent margins ([#222](https://github.com/joshka/betamax/pull/222))
- Keep GIF colors stable across frames ([#220](https://github.com/joshka/betamax/pull/220))
- Derive the framed gradient from the theme background's hue ([#216](https://github.com/joshka/betamax/pull/216))
- Keep captions steady when keyboard chips appear ([#214](https://github.com/joshka/betamax/pull/214))
- Bundle the SP Night Ghostty themes ([#204](https://github.com/joshka/betamax/pull/204))
- Render continuous window corners and smooth dots ([#203](https://github.com/joshka/betamax/pull/203))
- Capture app-driven window titles ([#202](https://github.com/joshka/betamax/pull/202))
- Render static titles in window bars ([#201](https://github.com/joshka/betamax/pull/201))
- Add configurable window bar color ([#200](https://github.com/joshka/betamax/pull/200))
- Add configurable window borders ([#198](https://github.com/joshka/betamax/pull/198))
- Add configurable window drop shadows ([#196](https://github.com/joshka/betamax/pull/196))
- Group runner presentation by feature ([#195](https://github.com/joshka/betamax/pull/195))
- Add configurable margin gradients ([#194](https://github.com/joshka/betamax/pull/194))
- Extract coherent frame decoration modules ([#193](https://github.com/joshka/betamax/pull/193))
- Inset captions by Padding when there is no margin ([#190](https://github.com/joshka/betamax/pull/190))
- Start the tape shell in the current directory ([#189](https://github.com/joshka/betamax/pull/189))
- Reduce CI and release turnaround time ([#178](https://github.com/joshka/betamax/pull/178))

## [0.1.22](https://github.com/joshka/betamax/compare/betamax-v0.1.21...betamax-v0.1.22) - 2026-10-10

### Other

- Clarify documentation prose ([#161](https://github.com/joshka/betamax/pull/161))
- Make checkpoint output tests deterministic ([#176](https://github.com/joshka/betamax/pull/176))
- Honor deadlines while draining terminal output ([#175](https://github.com/joshka/betamax/pull/175))
- Add settled terminal checkpoint assertions ([#173](https://github.com/joshka/betamax/pull/173))
- Support runtime terminal resize in tapes ([#172](https://github.com/joshka/betamax/pull/172))
- Add cell-based mouse input to tapes ([#171](https://github.com/joshka/betamax/pull/171))

## [0.1.21](https://github.com/joshka/betamax/compare/betamax-v0.1.20...betamax-v0.1.21) - 2026-09-19

### Other

- Unify Betamax release history ([#157](https://github.com/joshka/betamax/pull/157))

- Use one shared version for the CLI and core library, starting with 0.1.21.
- Consolidate release notes into one product changelog, including core improvements in CLI releases.

## [0.1.20](https://github.com/joshka/betamax/compare/betamax-v0.1.19...betamax-v0.1.20) - 2026-09-19

Includes [betamax-core 0.1.16](https://crates.io/crates/betamax-core/0.1.16).

### Added

- Bundle Aardvark Ink so the theme works on fresh machines and CI runners
  ([#158](https://github.com/joshka/betamax/pull/158)).

## [0.1.19](https://github.com/joshka/betamax/compare/betamax-v0.1.18...betamax-v0.1.19) - 2026-09-19

Includes [betamax-core 0.1.15](https://crates.io/crates/betamax-core/0.1.15).

### Fixed

- Render faint terminal text ([#156](https://github.com/joshka/betamax/pull/156)).
- Render underline and strikethrough ([#152](https://github.com/joshka/betamax/pull/152)).
- Fix capture playback speed scaling ([#150](https://github.com/joshka/betamax/pull/150)).

## [0.1.18](https://github.com/joshka/betamax/compare/betamax-v0.1.17...betamax-v0.1.18) - 2026-09-19

Includes [betamax-core 0.1.14](https://crates.io/crates/betamax-core/0.1.14).

### Other

- Add lossless animated and static WebP output ([#145](https://github.com/joshka/betamax/pull/145))
- Render terminal graphics with cached sprites ([#144](https://github.com/joshka/betamax/pull/144))

## [0.1.17](https://github.com/joshka/betamax/compare/e1e6c94f1a874e07595acf824ca0c5d53ca140e5...betamax-v0.1.17) - 2026-09-19

Includes [betamax-core 0.1.13](https://crates.io/crates/betamax-core/0.1.13).

### Other

- Use libghostty tracing logger ([#74](https://github.com/joshka/betamax/pull/74))
- Clarify Zig build requirements and troubleshooting ([#134](https://github.com/joshka/betamax/pull/134))
- Fix video playback timing ([#143](https://github.com/joshka/betamax/pull/143))
- Fix wide-glyph clipping and CJK fixture coverage ([#139](https://github.com/joshka/betamax/pull/139))
- Add controlled renderer fidelity fixtures ([#136](https://github.com/joshka/betamax/pull/136))

## [0.1.16](https://crates.io/crates/betamax/0.1.16) - 2026-09-19

Includes [betamax-core 0.1.12](https://crates.io/crates/betamax-core/0.1.12).

Published on crates.io on 2026-09-19; no GitHub tag or release was created.

### Other

- Add corner keyboard overlay locations
- Bump the rust group across 1 directory with 3 updates ([#107](https://github.com/joshka/betamax/pull/107))
- Anti-alias rounded overlay edges ([#98](https://github.com/joshka/betamax/pull/98))
- Polish keyboard overlay layout ([#96](https://github.com/joshka/betamax/pull/96))

## [0.1.15](https://github.com/joshka/betamax/compare/betamax-v0.1.14...betamax-v0.1.15) - 2026-06-23

Includes [betamax-core 0.1.11](https://crates.io/crates/betamax-core/0.1.11).

### Other

- Place presentation overlays outside terminal ([#94](https://github.com/joshka/betamax/pull/94))

## [0.1.14](https://github.com/joshka/betamax/compare/betamax-v0.1.13...betamax-v0.1.14) - 2026-06-22

Includes [betamax-core 0.1.10](https://crates.io/crates/betamax-core/0.1.10).

### Other

- Add keyboard overlay rendering ([#89](https://github.com/joshka/betamax/pull/89))
- Add caption behavior tests ([#90](https://github.com/joshka/betamax/pull/90))
- Add media captions ([#86](https://github.com/joshka/betamax/pull/86))

## [0.1.13](https://github.com/joshka/betamax/compare/betamax-v0.1.12...betamax-v0.1.13) - 2026-06-21

Includes [betamax-core 0.1.9](https://crates.io/crates/betamax-core/0.1.9).

### Other

- Align frame sizing with VHS ([#82](https://github.com/joshka/betamax/pull/82))

## [0.1.12](https://github.com/joshka/betamax/compare/betamax-v0.1.11...betamax-v0.1.12) - 2026-06-19

Includes [betamax-core 0.1.8](https://crates.io/crates/betamax-core/0.1.8).

### Added

- Embed bundled Ghostty themes ([#80](https://github.com/joshka/betamax/pull/80)).

## [0.1.11](https://github.com/joshka/betamax/compare/betamax-v0.1.10...betamax-v0.1.11) - 2026-06-16

Includes [betamax-core 0.1.7](https://crates.io/crates/betamax-core/0.1.7).

### Other

- Add media encoding progress ([#78](https://github.com/joshka/betamax/pull/78))

## [0.1.10](https://github.com/joshka/betamax/compare/betamax-v0.1.9...betamax-v0.1.10) - 2026-06-16

Includes [betamax-core 0.1.6](https://crates.io/crates/betamax-core/0.1.6).

### Other

- Trace Ghostty capture boundaries ([#72](https://github.com/joshka/betamax/pull/72))

## [0.1.9](https://github.com/joshka/betamax/compare/betamax-v0.1.8...betamax-v0.1.9) - 2026-06-16

Includes [betamax-core 0.1.5](https://crates.io/crates/betamax-core/0.1.5).

### Other

- Use static libghostty-vt builds ([#66](https://github.com/joshka/betamax/pull/66))
- Add homepage quick-start demo ([#60](https://github.com/joshka/betamax/pull/60))

## [0.1.8](https://github.com/joshka/betamax/compare/betamax-v0.1.7...betamax-v0.1.8) - 2026-06-15

Includes [betamax-core 0.1.4](https://crates.io/crates/betamax-core/0.1.4).

### Other

- Document Homebrew installation ([#58](https://github.com/joshka/betamax/pull/58))
- Add quick-start Betamax tape ([#56](https://github.com/joshka/betamax/pull/56))

## [0.1.7](https://github.com/joshka/betamax/compare/betamax-v0.1.6...betamax-v0.1.7) - 2026-06-15

Includes [betamax-core 0.1.3](https://crates.io/crates/betamax-core/0.1.3).

### Fixed

- Make cargo-binstall launchers report `betamax` in help and usage output.
- Publish corrected cargo-binstall archives in a patch release.

## [0.1.6](https://github.com/joshka/betamax/compare/betamax-v0.1.5...betamax-v0.1.6) - 2026-06-15

Includes [betamax-core 0.1.3](https://crates.io/crates/betamax-core/0.1.3).

### Other

- Add binary release install path ([#46](https://github.com/joshka/betamax/pull/46))

## [0.1.5](https://github.com/joshka/betamax/compare/betamax-v0.1.4...betamax-v0.1.5) - 2026-06-12

Includes [betamax-core 0.1.3](https://crates.io/crates/betamax-core/0.1.3).

### Other

- release ([#14](https://github.com/joshka/betamax/pull/14))

### Added

- forward terminal-to-host PTY replies back to child

## [0.1.4](https://github.com/joshka/betamax/compare/betamax-v0.1.3...betamax-v0.1.4) - 2026-05-07

Includes [betamax-core 0.1.2](https://crates.io/crates/betamax-core/0.1.2).

### Fixed

- Preserve elapsed capture time and coalesce identical frames so static GIF holds retain their duration.

## [0.1.3](https://github.com/joshka/betamax/compare/betamax-v0.1.2...betamax-v0.1.3) - 2026-05-07

Includes [betamax-core 0.1.1](https://crates.io/crates/betamax-core/0.1.1).

### Other

- Deepen documentation site

## [0.1.2](https://github.com/joshka/betamax/compare/betamax-v0.1.1...betamax-v0.1.2) - 2026-05-07

Includes [betamax-core 0.1.0](https://crates.io/crates/betamax-core/0.1.0).

### Other

- Fix CLI documentation link
- Expand CLI crate README

## [0.1.1](https://github.com/joshka/betamax/compare/betamax-v0.1.0...betamax-v0.1.1) - 2026-05-07

Includes [betamax-core 0.1.0](https://crates.io/crates/betamax-core/0.1.0).

### Other

- Bump CLI crate version
- Implement Ghostty-first tape runner

## 0.1.0 - Unreleased

Initial Betamax release.

- Adds a Rust-first VHS-style CLI for running tape files.
- Runs terminal sessions through `portable-pty` and `libghostty-vt`.
- Renders GIF and PNG outputs in process.
- Writes MP4 and WebM through `ffmpeg` when those output formats are requested.
- Supports structured JSON terminal state for snapshot-style terminal tests.
- Includes copied Ghostty themes and a `themes` command for listing theme names.
- Validates unknown `Set` keys and mismatched setting types before starting the shell.
- Provides MIT OR Apache-2.0 package metadata, release check recipes, and CI.

Known limitations:

- `Source`, `record`, `serve`, and `publish` are intentionally not implemented.
- MP4 and WebM require `ffmpeg` on `PATH`.
- Rendering is based on libghostty-vt state plus Betamax's Rust raster path, not Ghostty's full
  native renderer.
- Theme fidelity is limited to the fields Betamax currently reads from Ghostty theme files.
