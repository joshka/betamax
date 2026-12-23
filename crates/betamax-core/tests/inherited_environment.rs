//! Tapes do not inherit CI variables unless they ask to.
//!
//! This test changes the process environment, so it is the only one in this file.
#![cfg(unix)]

use std::path::Path;

use betamax_core::{Runner, Tape};
use indoc::indoc;

/// Run a tape that prints whether `CI` exists, then expects `expected`; return any failure report.
fn run(header: &str, expected: &str) -> Result<(), String> {
    let body = indoc! {r#"
        Set Width 1200
        Set Height 240
        Set TypingSpeed 0ms
        Set WaitTimeout 2s
        Type 'echo "ci:${CI-absent}"'
        Enter
        Wait+Screen /ci:[a-z]/
    "#};
    let tape = Tape::parse(&format!("{header}\n{body}AssertText \"{expected}\"")).unwrap();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("inherited-environment");
    Runner::new()
        .with_failure_dir(root)
        .run_artifacts(&tape)
        .map(|_| ())
        .map_err(|error| {
            let error = error.to_string();
            let bundle = error.rsplit_once("failure bundle: ").unwrap().1;
            std::fs::read_to_string(Path::new(bundle).join("report.txt")).unwrap()
        })
}

#[test]
fn ci_is_removed_unless_the_tape_keeps_it() {
    std::env::set_var("CI", "inherited");

    run("", "ci:absent").unwrap();
    run("Set Environment Inherit", "ci:inherited").unwrap();
    run("Env CI chosen", "ci:chosen").unwrap();

    // A tape that relied on CI fails with a report naming the variable, but not its value.
    let report = run("", "ci:inherited").unwrap_err();
    let removed = report
        .lines()
        .find(|line| line.starts_with("Removed:"))
        .unwrap();
    assert!(removed.contains("CI"), "{removed}");
    assert!(removed.contains("Set Environment Inherit"), "{removed}");
    assert!(!removed.contains("inherited"), "{removed}");
}
