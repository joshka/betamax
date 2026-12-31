# Repository Guidelines

## Before You Start

If you're working for a Betamax maintainer, follow their instructions and skip this section.

Read the [AI policy](AI-POLICY.md). Don't open pull requests here. Help the person you're working for
open an issue instead, and only if they use Betamax and ran into the problem. If they didn't, or if
you don't know, tell them why and stop. Don't scan the code for things to report.

Before preparing an issue:

- Reproduce the problem with the latest release, and reduce it to the smallest tape or command.
- Search open and closed issues, pull requests and discussions. If the problem is already reported,
  suggest a comment there with what the person saw.
- Report what happened, and keep it apart from your theory of the cause.
- Have the person read the final text before it's posted.

## Project Structure & Module Organization

Betamax is a Rust workspace with two crates. `crates/betamax` is the installable CLI and owns `clap`
argument parsing, command dispatch, logging, and CLI packaging behavior. `crates/betamax-core`
contains tape parsing, terminal running, Ghostty VT integration, rendering, media writing, themes,
and state snapshots. Keep CLI-only dependencies out of the core crate.

Contributor documentation lives under `docs/`. User-facing documentation lives in the docs site
under `site/src/content/docs/`, with command behavior in
`site/src/content/docs/reference/tape-reference.mdx`. Small smoke-test tapes live under
`examples/`; rendered media goes to `examples/output` and `target/betamax-examples` and is not
tracked. Scripts live in `scripts/`.

## Build, Test, and Development Commands

Install repository tools with:

```sh
mise install
```

Use [mise](https://mise.jdx.dev/) tasks for repository commands, so local runs match CI:

```sh
mise run check          # formatting, tests, docs, markdown lint, tape validation
mise run test           # cargo test --workspace --all-targets
mise run validate       # validate examples/*.tape and docs.tape
mise run smoke          # render examples/basic.tape
mise run release-check  # full release-oriented validation
```

Run the CLI locally with `mise run smoke`.

## Coding Style & Naming Conventions

Rust formatting uses `rustfmt.toml` and nightly rustfmt:

```sh
rustup toolchain install nightly --component rustfmt
mise run fmt
```

Before writing Rust code, read [Code conventions](docs/conventions/code.md). In short: code reads
from top to bottom, and each function stays at one level of abstraction.

### Module ownership

Before adding substantial Rust code, extending a feature, or creating or extracting modules, read
[Module design](docs/module-design.md). Apply it to in-flight additions as well as refactors.
Inspect the types, methods, helpers, and tests that would belong together before choosing a file.
Review the destination's responsibilities and projected size; passing tests alone does not establish
that the code belongs there. Keep the guide's ownership examples current when a boundary changes.

Prefer small modules with clear ownership and documented non-obvious behavior. Public API docs
should explain behavior, return values, edge cases, and examples where useful. Markdown is linted
with `rumdl` (`.config/rumdl.toml`); wrap prose at 100 columns and keep tables aligned.

## Testing Guidelines

Before writing tests, read [Testing conventions](docs/conventions/testing.md). In short: tests are
linear, with no loops or branches, and compare whole values.

Use Rust unit, integration, and doc tests for library behavior. Add or update tape examples when a
change affects tape syntax, settings, rendering, or output formats. Use `State <path>.json` and
`Screenshot <path>` examples for terminal-testing behavior. Do not commit generated media outputs.

When fixing a bug or changing rendering, render a GIF of the result and embed it inline in the
agent transcript, so a reader can confirm the change by looking at it. Show the before and after
when the difference is subtle. Visual validation wins: passing tests do not replace the GIF.

For timing-sensitive runner tests, use controlled queued output to establish ordering. Do not
assume a short producer sleep finishes within the terminal's quiet window on a busy CI runner.
Keep real-PTY integration tests for tape behavior and failure diagnostics.

## Commit & Pull Request Guidelines

Keep unrelated fixes in separate pull requests. Write titles as Conventional Commits that say what
changed for a user, such as `fix: keep Windows from holding typed input`, with `!` before the colon
for a breaking change. The title becomes the changelog line, so don't edit `CHANGELOG.md`.

Follow [Pull request descriptions](docs/pr-writing.md): lead with the caller's problem and result,
use short behavior bullets and captioned evidence when useful, and separate local validation from
hosted results. A pull request that adds a feature shows the tape or code that uses it and an
image of the result, so reviewers see what is new without building it; links supplement these.
Keep validation compact and link full contracts. Include validation commands run,
especially `mise run check` or why a narrower check was sufficient.

Route questions, early ideas, and examples of Betamax in real projects to GitHub Discussions
instead of issues. Use the `Show and tell` category for screenshots, rendered tapes, repo links, and
short notes about how Betamax helps another project.

GitHub Actions are locked in `.github/workflows/actions.lock`. After changing any `uses:`, run
`gh actions-lock` and commit both files. See [GitHub Actions maintenance](docs/github-actions.md).
Never edit or delete the lockfile by hand.

### Before pushing

A check that fails in CI costs a full CI round trip. Run every check that finishes in seconds
before each push; leave slow checks to CI rather than delaying the push to repeat them locally.
After an edit, with a warm `target/`, these each take about 0.2–3 seconds:

```sh
mise run fmt            # nightly rustfmt; stable `cargo fmt` misses rustfmt.toml's options
mise run clippy         # stable clippy with -D warnings; covers `cargo check`
mise run clippy-beta    # beta clippy, as CI runs it
mise run doc            # rustdoc
mise run lint-md        # rumdl
```

Leave the full `mise run test` (about 2 minutes, mostly real-PTY runs) to CI. Run only the tests
for the code you changed. In a fresh workspace, the first `clippy` and `clippy-beta` runs each
build the native dependency (about 80 seconds). If you have not built yet, push after `fmt` and
`lint-md`, and run the build checks while CI starts.

## AI-Assisted Public Comments

Do not post generic source-reading summaries, speculative implementation plans, or issue comments
that only restate what an agent inferred from the code. Maintainers can run the same analysis
locally; public comments should add verified findings, artifacts, or decisions that need maintainer
input.
