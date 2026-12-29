//! Shells that Windows users have get a clean prompt, and their exits are noticed.
#![cfg(windows)]

use std::time::{Duration, Instant};

use betamax_core::{Error, RunArtifacts, Runner, Tape};

fn run(shell: &str, commands: &str) -> Result<RunArtifacts, Error> {
    let tape = Tape::parse(&format!(
        "Set Shell {shell:?}\n\
         Set Columns 80\n\
         Set Rows 12\n\
         Set TypingSpeed 0ms\n\
         Set WaitTimeout 20s\n\
         Hide\n\
         {commands}"
    ))
    .unwrap();
    Runner::new().run_artifacts(&tape)
}

const SHELLS: [&str; 4] = ["cmd", "powershell", "pwsh", "bash"];

#[test]
fn the_first_screen_is_only_a_prompt() {
    for shell in SHELLS {
        run(shell, r"Wait+Prompt Wait+Screen@1s /^\s*>\s*$/")
            .unwrap_or_else(|error| panic!("{shell}: {error}"));
    }
}

#[test]
fn commands_run_and_return_to_the_prompt() {
    for shell in SHELLS {
        run(
            shell,
            r#"Type "echo hello" Enter Wait+Prompt Wait+Screen@1s /(?m)^hello\s*$/"#,
        )
        .unwrap_or_else(|error| panic!("{shell}: {error}"));
    }
}

#[test]
fn an_exit_status_is_checked() {
    for shell in SHELLS {
        run(shell, "Type \"exit 3\"\nEnter\nAssertExit 3")
            .unwrap_or_else(|error| panic!("{shell}: {error}"));
    }
}

#[test]
fn a_wait_ends_when_the_shell_exits() {
    for shell in SHELLS {
        let started = Instant::now();
        let error = run(shell, "Type \"exit 3\"\nEnter\nWait+Screen@60s \"never\"")
            .unwrap_err()
            .to_string();
        assert!(error.contains("exited with status 3"), "{shell}: {error}");
        assert!(started.elapsed() < Duration::from_secs(30), "{shell}");
    }
}

#[test]
fn ctrl_c_interrupts_a_command() {
    for shell in ["cmd", "powershell", "pwsh"] {
        run(
            shell,
            "Type \"ping -n 60 127.0.0.1\"\nEnter\nWait+Screen \"bytes=32\"\nCtrl+C\nWait+Prompt",
        )
        .unwrap_or_else(|error| panic!("{shell}: {error}"));
    }
}

#[test]
fn a_program_path_may_leave_out_its_extension() {
    run(r"C:\Windows\System32\cmd /D /C exit 4", "AssertExit 4").unwrap();
}

#[test]
fn a_run_without_a_capture_types_into_the_shell() {
    let path = std::env::temp_dir().join(format!("betamax-typed-{}.txt", std::process::id()));
    let command = format!("echo typed>{}", path.display());
    let tape = Tape::parse(&format!(
        "Set Shell \"cmd\"\nType '{command}'\nEnter\nSleep 1s"
    ))
    .unwrap();
    Runner::new().run(&tape).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(written.trim(), "typed");
}

#[test]
fn powershell_keeps_its_prompt_while_a_line_is_unfinished() {
    for shell in ["powershell", "pwsh"] {
        run(
            shell,
            r#"Wait+Prompt Type "'a' | % {" Wait+Screen@5s /^\s*> 'a' \| % \{\s*$/"#,
        )
        .unwrap_or_else(|error| panic!("{shell}: {error}"));
    }
}
