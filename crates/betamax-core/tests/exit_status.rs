//! `AssertExit` checks the program the tape started and never passes while it is running.

use std::time::{Duration, Instant};

use betamax_core::{RunArtifacts, Runner, Tape};

fn run(commands: &str) -> betamax_core::Result<RunArtifacts> {
    let tape = Tape::parse(&format!(
        "Set Preset Bare\nSet Columns 40\nSet Rows 8\nSet TypingSpeed 0ms\nHide\n{commands}"
    ))?;
    Runner::new().run_artifacts(&tape)
}

fn error(commands: &str) -> String {
    run(commands).unwrap_err().to_string()
}

#[test]
fn passes_when_the_program_exits_with_the_status() {
    run(r#"Set Shell "sh -c 'exit 3'" AssertExit 3"#).unwrap();
}

#[test]
fn waits_for_a_program_that_exits_later() {
    run(r#"Set Shell "sh -c 'sleep 1; exit 3'" AssertExit 3"#).unwrap();
}

#[test]
fn another_status_fails_without_waiting_out_the_limit() {
    let started = Instant::now();
    let error = error(r#"Set Shell "sh -c 'exit 3'" AssertExit@60s 0"#);
    assert!(
        error.contains("expected exit status 0, but sh exited with status 3"),
        "{error}"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn exit_passes_on_the_status_of_a_typed_command() {
    run(r#"Set Shell "bash" Type "(exit 3); exit" Enter AssertExit 3"#).unwrap();
}

#[test]
fn exec_replaces_the_shell_with_the_checked_program() {
    run(r#"Set Shell "bash" Type "exec sh -c 'exit 3'" Enter AssertExit 3"#).unwrap();
}

#[test]
fn a_running_shell_fails_whatever_its_last_command_returned() {
    for status in [0, 1] {
        let error = error(&format!(
            r#"Set Shell "bash" Type "false" Enter AssertExit@500ms {status}"#
        ));
        assert!(
            error.contains("bash is still running after 500ms (@duration)"),
            "{error}"
        );
        assert!(error.contains("end the line with `; exit`"), "{error}");
    }
}

#[test]
fn zero_duration_does_not_wait_for_exit() {
    let error = error(r#"Set Shell "sh -c 'sleep 30'" AssertExit@0s 0"#);
    assert!(
        error.contains("still running (checked once; @duration is 0s)"),
        "{error}"
    );
}

#[test]
#[cfg(unix)]
fn a_program_killed_by_a_signal_matches_no_status() {
    // 1 is the code portable-pty reports alongside a signal, and 143 is how a shell reports it.
    for status in [0, 1, 143] {
        let error = error(&format!(
            r#"Set Shell "sh -c 'kill -TERM $$'" AssertExit {status}"#
        ));
        assert!(error.contains("was killed by a signal"), "{error}");
    }
}

#[test]
fn a_background_process_holding_the_terminal_does_not_delay_the_result() {
    let started = Instant::now();
    run(r#"Set Shell "sh -c 'trap \"\" HUP; sleep 30 & exit 4'" AssertExit 4"#).unwrap();
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn the_last_output_is_on_screen_after_the_program_exits() {
    run(r#"Set Shell "sh -c 'sleep 1; echo goodbye'" AssertExit 0 AssertText@0s "goodbye""#)
        .unwrap();
}
