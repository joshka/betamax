# Contributing

The most helpful contribution is telling me what happened when you used Betamax.

## Open an issue, not a pull request

I use coding agents to work on Betamax, so writing the code is rarely what holds a fix up. A pull
request encodes your view of how something should work, and I still have to work out whether it
matches mine. Knowing that you hit a bug, or that you can confirm one, is what I can't get any other
way.

[Open an issue](https://github.com/joshka/betamax/issues/new/choose) when you hit a bug or need
something Betamax can't do. First search the existing issues. If yours is already there, add what
you saw. Include:

- what you were using Betamax for
- the smallest tape or command that shows the problem
- what happened, and what you expected
- your Betamax version, platform and shell

If you already have a fix, link your branch in the issue. I may use it, or fix the problem another
way.

If you use AI tools, read the [AI policy](AI-POLICY.md) too.

The rest of this guide is for people and agents working on the code, including in a fork.

## Project shape

Betamax is a Rust workspace with two crates:

- `crates/betamax`: the CLI crate published as `betamax`.
- `crates/betamax-core`: the reusable terminal runner, parser, renderer, media, and state logic.

The CLI is the primary product. Keep command-line behavior, release installability with
`cargo binstall betamax`, and generated terminal output in mind when changing shared code.

The core crate should avoid CLI-only dependencies such as `clap`. Put argument parsing, terminal
logging setup, and command dispatch in the CLI crate; put tape parsing, running, rendering, and
artifact generation in the core crate.

## Development setup

Install the repository tools with [mise][mise]:

```sh
mise install
```

The checked-in `.mise.toml` installs [rumdl][rumdl], Node, and [pnpm][pnpm]. Other toolchain managers
can work too, including [Nix][nix]. If you use another approach, contributions with tested setup
instructions are welcome.

Rust itself is managed with [rustup][rustup].

The workspace `rust-version` declares the minimum supported compiler, but CI does not test that
version separately. Raise it only when Betamax code or dependencies require a newer compiler.

Rust formatting uses nightly rustfmt because `rustfmt.toml` enables unstable formatting options:

```sh
rustup toolchain install nightly --component rustfmt
```

List available tasks with:

```sh
mise tasks ls
```

## Before opening a pull request

Run the same broad check used by CI:

```sh
mise run check
```

This runs nightly formatting, stable and beta clippy, tests, doctests, documentation generation,
Markdown linting, and tape validation. For release-oriented changes, run the larger check:

```sh
mise run release-check
```

`mise run release-check` also checks dependency policy, direct dependency freshness, direct minimal
versions, packaging, install smoke testing, and rendering the basic smoke tape.

## Useful checks

Use narrower commands while iterating:

```sh
mise run fmt
mise run fmt-check
mise run clippy
mise run clippy-beta
mise run test
mise run doc-test
mise run doc
mise run lint-md
mise run validate
mise run smoke
```

Dependency maintenance has dedicated recipes:

```sh
mise run dependency-policy
mise run outdated
mise run minimal-versions
```

If those checks require missing Cargo subcommands, install them with Cargo:

```sh
cargo install cargo-deny cargo-outdated cargo-hack --locked
```

## Tape behavior

Tape compatibility is documented in the [tape reference][tape-reference], whose source is
[`site/.../reference/tape-reference.mdx`][tape-reference-src]. When changing parser or runner
behavior, update that page next to the code change so users can answer these questions from one
place:

- which command or setting is supported;
- what the default value is;
- when the command is allowed;
- what output or side effects it produces;
- which edge cases intentionally error.

VHS differences belong in [docs/vhs-differences.md](docs/vhs-differences.md). Roadmap and future
fidelity work belongs in [docs/roadmap.md](docs/roadmap.md), not in the VHS differences list.

## Documentation style

Markdown is linted with [rumdl][rumdl] through `mise run lint-md`.

- Wrap prose at 100 columns.
- Use fenced code blocks with a language when the language is known.
- Use `1.` for every numbered-list item.
- Keep Markdown tables aligned.
- Do not check generated GIF, PNG, MP4, or WebM output into the repository.

Rust documentation should explain return values, edge cases, and decisions that the code does not
make clear. Document private items when their names and implementation leave those questions open.

## READMEs, examples, and media

The GitHub README points readers to the right page, and the crates.io README shows what Betamax
does. Detail belongs on the docs site. See [READMEs and media](docs/readmes-and-media.md) before
editing either README, refreshing the hero recording, or uploading example media.

## Pull requests

Keep unrelated fixes in separate pull requests.

Write the title as a [Conventional Commit][conventional-commits] that says what changed for a user,
such as `fix: keep Windows from holding typed input`. Pull requests are squashed, and the title
becomes the changelog line. See [Release notes](#release-notes).

Pull requests should explain user-visible behavior, mention relevant docs or examples, and list the
validation commands run. If `mise run check` was not run, note which narrower check was sufficient
and why.

Questions, early ideas, and examples of Betamax in real projects should go to
[Discussions](https://github.com/joshka/betamax/discussions) instead of issues. The
[Show and tell](https://github.com/joshka/betamax/discussions/categories/show-and-tell) category is
for screenshots, rendered tapes, repo links, and short notes about how Betamax helps another
project.

## Release notes

Don't edit [CHANGELOG.md](CHANGELOG.md) in your pull request. [release-plz][release-plz] writes it
from pull request titles, so choose the type that matches the change:

- `feat`, `fix` and `perf` titles appear in the changelog.
- `build`, `chore`, `ci`, `docs`, `refactor`, `style` and `test` titles don't.
- For a breaking change, add `!` before the colon, such as `feat!: run tapes on Windows`, and add an
  entry to the [upgrade notes](site/src/content/docs/reference/upgrade-notes.mdx).

[Writing release notes](docs/development.md#writing-release-notes) covers the rest.

[conventional-commits]: https://www.conventionalcommits.org/
[rumdl]: https://rumdl.dev/
[mise]: https://mise.jdx.dev/
[nix]: https://nixos.org/
[pnpm]: https://pnpm.io/
[release-plz]: https://release-plz.dev/
[rustup]: https://rustup.rs/
[tape-reference]: https://www.joshka.net/betamax/reference/tape-reference/
[tape-reference-src]: site/src/content/docs/reference/tape-reference.mdx
