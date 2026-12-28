//! Tapes without `Set Shell` run in bash, or cmd on Windows, like VHS, whatever the host user's
//! `$SHELL` is.

use betamax_core::{Runner, Tape};
use indoc::indoc;

#[test]
#[cfg(windows)]
fn tape_without_set_shell_runs_cmd() {
    let tape = Tape::parse(indoc! {r#"
        Set TypingSpeed 0ms
        Hide
        Type "echo shell:%CMDCMDLINE%"
        Enter
        Wait+Screen /shell:.*cmd/
        "#})
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}

#[test]
#[cfg(unix)]
fn tape_without_set_shell_runs_bash() {
    let tape = Tape::parse(indoc! {r#"
        Set Width 1200
        Set Height 240
        Set TypingSpeed 0ms
        Set WaitTimeout 2s
        Hide
        Type 'echo "shell:${BASH_VERSION:+bash}"'
        Enter
        Wait+Screen /shell:bash/
        "#})
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}
