# Development

Common development commands are available as [mise][mise] tasks. Install the repository tools and
the documentation site dependencies with mise and [pnpm][pnpm]:

```sh
mise install
pnpm install
mise run check
```

## Toolchain requirements

Betamax builds with Rust alone. Its terminal engine is [qwertty-term][qwertty-term], a Rust port of
Ghostty's VT library. `betamax-core` uses it through `qwertty-term-vt-compat`, which has the same API
as the `libghostty-vt` crate and is imported under that name.

Run development and packaging commands through mise, which also installs the Markdown and docs site
tools:

```sh
mise install
mise run test
mise run build-release -- aarch64-apple-darwin
```

The docs site's [Development page][site-development] covers building from source.

## Formatting

Rust formatting uses [rustfmt.toml](../rustfmt.toml). The config intentionally uses unstable
rustfmt options such as grouped imports, comment wrapping, and doc comment formatting, so formatting
requires nightly rustfmt installed with [rustup][rustup]:

```sh
mise run fmt-check
```

Clippy runs on stable and beta. Stable is the baseline, and beta catches new lints before they
reach the next stable release:

```sh
mise run clippy
mise run clippy-beta
```

Markdown linting uses [rumdl] with [.config/rumdl.toml](../.config/rumdl.toml). It enforces aligned
table columns via `table-format` and ignores table rows for `line-length` checks. Run
`rumdl fmt .` to fix table alignment and other fixable issues.

[rumdl]: https://rumdl.dev/

## Rust version policy

The workspace `rust-version` declares the minimum supported compiler, but CI does not test that
version separately. Raise it only when Betamax code or dependencies require a newer compiler.
Routine CI follows the current stable compiler, with beta clippy used as an early warning for
upcoming lint changes.

## Checks

See [Measuring capture performance](capture-performance.md) for workloads and comparison methods.

Useful targeted checks:

```sh
mise run test
mise run doc-test
mise run doc
mise run lint-md
mise run validate
mise run docs-site-check
mise run docs-site-build
```

Dependency policy is enforced with [cargo-deny][cargo-deny]:

```sh
mise run dependency-policy
```

Docs dependencies are intentionally limited to [Astro][astro], [Starlight][starlight], Astro's
checker, and [TypeScript][typescript]. Prefer normal grouped pnpm updates first:

```sh
pnpm update
mise run docs-site-check
mise run docs-site-build
mise run pnpm-audit
```

Use `pnpm.overrides` only when upstream packages still resolve vulnerable transitive versions after
a normal update. Remove overrides once the direct docs dependencies naturally resolve patched
versions.

Release-oriented checks are kept as mise tasks so local and CI behavior stay aligned:

```sh
mise run release-check
mise run package
mise run package-cli-verify
mise run install-smoke
```

`mise run package-cli-verify` and `mise run publish-dry-run-cli` require the matching `betamax-core`
version to already be available from crates.io, because Cargo rewrites the workspace path
dependency into a registry dependency when packaging the CLI crate.

Install the CLI from the checkout with:

```sh
mise run install-local
```

## Docs site

The [Starlight][starlight] docs site lives under `site/` and is published to
<https://www.joshka.net/betamax/>. Run it locally with:

```sh
pnpm install
mise run docs-site-dev
```

## Release archives

Users install Betamax as described in the site's
[Quick start](https://www.joshka.net/betamax/quick-start/#install): Homebrew from
[joshka/homebrew-tap][homebrew-tap], [cargo-binstall][cargo-binstall], or mise's `packslip` backend.
The `sign-release-manifest` job signs a [packslip](https://packslip.dev) manifest of the uploaded
archives with read-only access to the release, and `upload-release-manifest` attaches it. Each
build job attests its archive before uploading it; the signing job checks those attestations and
links them from the manifest instead of making its own. mise and
cargo-binstall read the same archives, so renaming them or changing the tag format breaks both.

Consumers pin the signer: the repository and the workflow file. Keep signing in
`.github/workflows/release-plz.yml`; moving it to another workflow file makes consumers ask for
approval of the next release. The published signer fingerprint is `ps1_bhdbr6k4ktbuamxnsuhnrmnl6q`
(`packslip pin packslip.sigstore.json` on a release bundle prints it); update the quick start if it
ever changes.

The CLI crate declares `[package.metadata.binstall]` in
[`crates/betamax/Cargo.toml`](../crates/betamax/Cargo.toml). The metadata points cargo-binstall at
GitHub Release assets named `betamax-<version>-<target>.tgz` on release tags named
`betamax-v<version>`. This follows cargo-binstall's [package support metadata][binstall-support]
model. Those archive names must stay aligned with
[`release-plz.yml`](../.github/workflows/release-plz.yml).

The terminal engine is compiled into the binary. The cargo-binstall archive therefore only needs
the `betamax` executable and does not need a companion shared library payload.

The Windows archive also holds Microsoft's console host, `conpty.dll` and `OpenConsole.exe`, which
Betamax loads from its own directory. cargo-binstall installs only `betamax.exe`, so those installs
use the host built into Windows.

Linux archives need glibc 2.34 or newer: Ubuntu 22.04+, Debian 12+, RHEL 9+ and Amazon Linux 2023.
The release jobs run on current Ubuntu runners but link with [cargo-zigbuild][cargo-zigbuild]
against glibc 2.34 stubs, so the floor does not follow the runner image. cargo-zigbuild uses
[Zig][zig] as the linker, so those jobs install it; nothing else needs Zig.
[`scripts/check-glibc-floor.sh`](../scripts/check-glibc-floor.sh) fails the release job if the
binary references a newer glibc symbol version.

macOS archives need macOS 14 or newer. They also build on Linux with cargo-zigbuild, because GitHub
is short of macOS runners. [`scripts/macos-link-stubs`](../scripts/macos-link-stubs/README.md) stands in
for the parts of Apple's SDK the linker needs. CI's `cross-macos` job runs the same build on pull
requests and uploads the binaries, which can't run on Linux, so you can try them on a Mac.

## Scripts and tasks

Use mise tasks as the primary developer entrypoints. They load the repository toolchain before
running scripts or Cargo commands:

```sh
mise run render-examples
mise run upload-readme-assets
mise run build-release -- aarch64-apple-darwin
```

Scripts in [`scripts/`](../scripts/) remain small implementation details behind those tasks. Call
them directly only when you already have the mise environment active or are debugging the script
itself.

[`scripts/package-binstall-archive.sh`](../scripts/package-binstall-archive.sh) is release
workflow-only. Run `mise run build-release -- <target>` first, then pass the same target and
version to the packaging script. The script writes the cargo-binstall archive path to stdout so the
GitHub workflow can upload that exact file.

## Releases

Starting with 0.1.21, `betamax` and `betamax-core` inherit one version from
`workspace.package.version`. Release-plz updates that shared version for either crate's changes,
so both crates are published together, including releases that only change the CLI.

The CLI owns the root `CHANGELOG.md` and includes core commits through `changelog_include`.
Core does not write a second changelog; its GitHub release links to the matching CLI release notes.
Keep `version.workspace = true` in both crate manifests. A `version_group` is unnecessary because
Cargo already enforces the shared version. This follows release-plz's
[single-changelog guidance](https://github.com/release-plz/release-plz/blob/main/website/docs/extra/single-changelog.md).

Earlier versions remain unchanged. Their product changelog entries identify the core version from
the released CLI lockfile; core notes appear in the first CLI release that shipped that version.

Releases are managed by [release-plz][release-plz] in
[`.github/workflows/release-plz.yml`](../.github/workflows/release-plz.yml). The release job uses
crates.io [Trusted Publishing][trusted-publishing], so it does not read `CARGO_REGISTRY_TOKEN` and
must be configured on crates.io before it can publish a crate version.

The workflow uses [release-plz action outputs][release-plz-outputs] to build binary release assets
in the same workflow run. That avoids needing a personal access token or GitHub App token just to
trigger another workflow: release-plz's [GitHub token guidance][release-plz-token] documents that
events created with the default `GITHUB_TOKEN` do not start follow-up workflow runs.

Configure a trusted publisher for each published crate:

- crate: `betamax-core` and `betamax`
- repository: `joshka/betamax`
- workflow: `release-plz.yml`
- environment: `release`

`release-plz-release` publishes crate versions that exist on `main` but
are not yet on crates.io, then creates GitHub releases and tags.
`release-plz-pr` opens or updates the release PR that prepares the next version and changelog
entry. It checks out current `main` after acquiring its serialized job slot, so queued pushes do
not regenerate the PR from an older workflow revision. Configure `RELEASE_PLZ_TOKEN` with a
personal access token that can update repository contents and pull requests. This token is used
only for preparing the PR; its updates trigger normal CI and CodeQL checks automatically.
Publishing and archive uploads continue to use the job-scoped `GITHUB_TOKEN`.
To retry a refresh without publishing, dispatch the workflow with `operation=release-pr`:

```sh
gh workflow run release-plz.yml --repo joshka/betamax --field operation=release-pr
```

### Writing release notes

- **Every PR:** say in the title what changed for a user, and choose the commit type to match. The
  title becomes the changelog line.
- **Breaking PRs:** mark the title with `!` and add an entry to the
  [upgrade notes](../site/src/content/docs/reference/upgrade-notes.mdx) in the same PR.
- **Minor releases:** merge an introduction (below) before the release PR.
- **Patch releases:** nothing extra is needed.

### Release introductions

Release-plz writes the changelog entry from commit titles: breaking changes first, then what was
added, fixed, or made faster. It leaves out `build`, `chore`, `ci`, `docs`, `refactor`, `style`, and
`test` commits unless they are breaking. A release with nothing else says "Internal changes only."

To open an entry with a few sentences of your own, add `.github/release-intro.md` to `main`. The
first line must name the version:

```markdown
<!-- 0.7.0 -->
Recordings can now do something new. Write each paragraph on one line.

- **Highlight:** what it does for the reader.
```

The release PR shows the text at the top of the entry, and the GitHub release copies it from there.
Other versions ignore the file, so it can be merged early and left in place after the release.
Replace it when you write the next one.

Don't edit the changelog on the release PR's branch: when `main` moves, release-plz closes that PR
and opens a new one without the edit. After a release, correct `CHANGELOG.md` with an ordinary PR
and edit the GitHub release separately.

The release PR runs the full CI suite. Its final required check also verifies that the PR includes
current `main`; a stale release must wait for release-plz's next refresh. After merging a release
PR, the duplicate push-triggered CI and CodeQL jobs are skipped to leave runners available for
publishing. Ordinary merges, pull requests, and scheduled CodeQL scans retain their checks.

CI caches dependency build artifacts. Cache keys
include runner platform, architecture, Rust toolchains, Cargo manifests/lockfile, mise tooling, and
native-build environment settings. Release builds use separate target-specific keys. The fresh
installation smoke test still installs into an empty prefix, but reuses Cargo's dependency cache
and target directory instead of downloading and rebuilding every dependency from scratch.
The first run populates these caches; later compatible runs can restore them.

Binary release assets are built by the `prepare-release-assets`, `release-assets`, and
`release-assets-windows` jobs in [`release-plz.yml`](../.github/workflows/release-plz.yml) after
release-plz reports that the `betamax` package was released. Release-plz remains the owner of
crates.io publishing, tags, changelog content, and GitHub Release creation; the asset jobs upload
cargo-binstall archives for supported targets.

The `bump-homebrew-tap` job then updates the formula in [joshka/homebrew-tap][homebrew-tap]. The
formula runs `betamax completion` and `betamax man` during installation, so changing those commands'
names or flags also needs a formula change.

## Platform and tooling notes

Betamax supports macOS, Linux, and Windows. On Windows a console host sits between the shell and
Betamax. CI runs the tests with the host built into Windows and with the newer one Microsoft
publishes as a [package][conpty-package], which `scripts/fetch-conpty.sh` downloads. Betamax uses the
packaged host when `conpty.dll` and `OpenConsole.exe` are beside `betamax.exe`.

Betamax writes GIF, PNG, screenshots, and state JSON in process. MP4 and WebM require
[ffmpeg][ffmpeg] on `PATH`. Video output fails at runtime if ffmpeg is missing.

See [Video encoding](https://www.joshka.net/betamax/authoring/outputs/#video-encoding) for
installing ffmpeg.

## READMEs and media

See [READMEs and media](readmes-and-media.md) for what each README is for, crates.io rendering
limits, refreshing the hero recording, and uploading example media.

[astro]: https://astro.build/
[binstall-support]: https://github.com/cargo-bins/cargo-binstall/blob/main/SUPPORT.md
[cargo-binstall]: https://github.com/cargo-bins/cargo-binstall
[cargo-zigbuild]: https://github.com/rust-cross/cargo-zigbuild
[cargo-deny]: https://github.com/EmbarkStudios/cargo-deny
[ffmpeg]: https://ffmpeg.org/
[homebrew-tap]: https://github.com/joshka/homebrew-tap
[mise]: https://mise.jdx.dev/
[pnpm]: https://pnpm.io/
[qwertty-term]: https://github.com/joshka/qwertty-term
[release-plz]: https://release-plz.dev/
[release-plz-outputs]: https://release-plz.dev/docs/github/output
[release-plz-token]: https://release-plz.dev/docs/github/token#how-to-trigger-further-workflow-runs
[rustup]: https://rustup.rs/
[starlight]: https://starlight.astro.build/
[trusted-publishing]: https://doc.rust-lang.org/cargo/reference/registry-authentication.html#trusted-publishing
[typescript]: https://www.typescriptlang.org/
[zig]: https://ziglang.org/
[site-development]: https://www.joshka.net/betamax/reference/development/
[conpty-package]: https://www.nuget.org/packages/Microsoft.Windows.Console.ConPTY
