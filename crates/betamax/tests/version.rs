//! Runs the built `betamax` and checks where its output names the version.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Write a one-command tape that fails to parse, so running it never starts a shell.
fn unknown_command_tape(test: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("version-{test}.tape"));
    fs::write(&path, "MouseTeleport 3 4").unwrap();
    path
}

fn betamax(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_betamax"))
        .args(args)
        .env("NO_COLOR", "1")
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> &str {
    std::str::from_utf8(&output.stderr).unwrap()
}

#[test]
fn progress_line_names_the_version_unless_quiet() {
    let tape = unknown_command_tape("progress");
    let tape = tape.to_str().unwrap();

    let stdout = String::from_utf8(betamax(&["run", tape]).stdout).unwrap();
    assert!(
        stdout.contains(&format!("betamax {VERSION}: running {tape}")),
        "{stdout}"
    );
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    assert!(betamax(&["run", "-q", tape]).stdout.is_empty());
}

#[test]
fn unknown_tape_commands_name_the_version_and_suggest_upgrading() {
    let tape = unknown_command_tape("command");
    let tape = tape.to_str().unwrap();
    for command in ["run", "validate"] {
        let output = betamax(&[command, tape]);
        assert!(!output.status.success());
        let error = stderr(&output);
        assert!(
            error.contains(&format!("betamax {VERSION} has no command")),
            "{error}"
        );
        assert!(error.contains("help: check the spelling"), "{error}");
        assert!(error.contains("/reference/tape-reference/"), "{error}");
    }
}

#[test]
fn help_links_to_the_docs() {
    for args in [
        &["--help"][..],
        &["new", "--help"],
        &["run", "--help"],
        &["themes", "--help"],
        &["validate", "--help"],
    ] {
        let help = String::from_utf8(betamax(args).stdout).unwrap();
        assert!(help.contains("\nDocs: https://"), "{help}");
    }
}

#[test]
fn unknown_flags_and_subcommands_name_the_version() {
    for (args, kind) in [
        (&["run", "--teleport", "demo.tape"][..], "flag"),
        (&["teleport"][..], "command"),
    ] {
        let output = betamax(args);
        assert_eq!(output.status.code(), Some(2));
        let error = stderr(&output);
        let tip = format!("tip: this is betamax {VERSION}; upgrade if the docs list this {kind}:\n       https://");
        assert!(error.contains(&tip), "{error}");
    }

    let output = betamax(&["run", "demo.tape", "extra"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!stderr(&output).contains(VERSION), "{}", stderr(&output));
}
