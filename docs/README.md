# Betamax documentation

- [Tape reference][tape-reference]: supported tape outputs, settings with defaults, and command
  behavior. It lives only on the docs site; [tape-reference.md](tape-reference.md) points to its
  source.
- [Terminal testing](terminal-testing.md): using Betamax tapes and state JSON for CLI/TUI tests.
- [Renderer Fidelity](renderer-fidelity.md): controlled renderer fixtures, image assertions, and
  known coverage limits.
- [PR-built CLI Previews](action-previews.md): action galleries, playback checks and trust boundary
  boundaries.
- [State JSON](state-json.md): generated terminal-state snapshot format and serialization tradeoffs.
- [Differences from VHS](vhs-differences.md): architecture, parity, intentional omissions, and
  remaining fidelity gaps.
- [Roadmap](roadmap.md): suggested follow-up work that is not part of the VHS differences list.
- [Development](development.md): local checks, formatting, packaging checks, and releases.
- [GitHub Actions maintenance](github-actions.md): the actions lockfile, Renovate bumps, and
  fixing a failed lockfile check.
- [READMEs and media](readmes-and-media.md): which README serves which reader, crates.io limits,
  and refreshing the hero recording and example media.
- [Module design](module-design.md): feature ownership, extending modules, choosing siblings or
  children, and reviewing boundaries and size.
- [Code conventions](conventions/code.md): how functions, types, and changes should read.
- [Testing conventions](conventions/testing.md): linear tests, named cases, and regression tests.
- [Pull request descriptions](pr-writing.md): caller context, scannable behavior, visual evidence,
  and validation reporting.

[tape-reference]: https://www.joshka.net/betamax/reference/tape-reference/
