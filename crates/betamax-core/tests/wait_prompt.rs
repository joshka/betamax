//! `Wait+Prompt` waits for the shell itself, not for text that looks like a prompt.

use std::process::{Command, Stdio};

use betamax_core::{Error, Runner, Tape};

/// Shells whose prompts Betamax marks. Bash is always tested; the others only where installed.
fn shells() -> Vec<&'static str> {
    let installed = |shell: &&str| {
        *shell == "bash"
            || Command::new(shell)
                .args(["-c", "exit"])
                .stdin(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
    };
    ["bash", "zsh", "fish"]
        .into_iter()
        .filter(installed)
        .collect()
}

fn run(shell: &str, commands: &str) -> Result<(), Error> {
    let tape = Tape::parse(&format!(
        "Set Shell {shell:?}\n\
         Set Width 1000\n\
         Set Height 400\n\
         Set TypingSpeed 20ms\n\
         Set WaitTimeout 10s\n\
         Hide\n\
         {commands}"
    ))
    .unwrap();
    Runner::new().run_artifacts(&tape).map(drop)
}

/// Run `commands` in every installed shell at once, since most of the time is spent waiting.
fn run_in_each_shell(commands: &str) {
    std::thread::scope(|scope| {
        for shell in shells() {
            scope.spawn(move || {
                run(shell, commands).unwrap_or_else(|error| panic!("{shell}: {error}"));
            });
        }
    });
}

#[test]
fn output_that_looks_like_a_prompt_does_not_end_the_wait() {
    // The cursor rests after `<html>`, which a plain `Wait` takes for the prompt.
    run_in_each_shell(
        r#"
        Wait+Prompt
        Type "printf '<html>'; sleep 1; echo do''ne"
        Enter
        Wait+Prompt
        AssertText@0s "done"
        "#,
    );
}

#[test]
fn a_command_without_output_is_waited_for() {
    run_in_each_shell(
        r#"
        Type "sleep 0.5"
        Enter
        Wait+Prompt
        Type "clear"
        Enter
        Wait+Prompt
        AssertAbsent@50ms "sleep"
        "#,
    );
}

#[test]
fn typed_text_must_be_cleared_first() {
    run_in_each_shell(
        r#"
        Wait+Prompt
        Type "unfinished"
        Wait+Line "unfinished"
        Ctrl+C
        Wait+Prompt
        "#,
    );
    let error = run(
        "bash",
        "Type 'unfinished'\nWait+Line 'unfinished'\nWait+Prompt@200ms",
    );
    let error = error.unwrap_err().to_string();
    assert!(error.contains("not returned to an empty prompt"), "{error}");
}

#[test]
fn resizing_keeps_an_empty_prompt_empty() {
    run_in_each_shell(
        r#"
        Type "seq 30"
        Enter
        Wait+Prompt
        Resize 60 8
        Wait+Prompt
        Resize 90 12
        Wait+Prompt
        "#,
    );
}

#[test]
fn a_prompt_redrawn_after_a_resize_is_still_empty() {
    // The Windows console host redraws the prompt shortly after the resize, on another row.
    run_in_each_shell(
        r#"
        Type "seq 30"
        Enter
        Wait+Prompt
        Resize 60 8
        Sleep 500ms
        Resize 90 12
        Sleep 500ms
        Wait+Prompt@1s
        "#,
    );
}

#[test]
fn bash_keeps_the_marker_when_a_tape_changes_the_prompt() {
    run(
        "bash",
        r#"
        Env PS1 "$ "
        Wait+Prompt
        AssertText@0s "$ "
        Type "PS1='custom: '"
        Enter
        Wait+Prompt
        Type "sleep 0.5; echo do''ne"
        Enter
        Wait+Prompt
        AssertText@0s "done"
        "#,
    )
    .unwrap();
}

#[test]
fn bash_hook_is_invisible_to_the_tape() {
    run(
        "bash",
        r#"
        Type "echo exported=$(env | grep -c ^PROMPT_COMMAND); (exit 7)"
        Enter
        Wait+Prompt
        AssertText@0s "exported=0"
        Type "echo status=$?; set -x"
        Enter
        Wait+Prompt
        AssertText@0s "status=7"
        AssertAbsent@50ms "133"
        "#,
    )
    .unwrap();
}

#[test]
fn zsh_marks_a_prompt_the_tape_sets() {
    if !shells().contains(&"zsh") {
        return;
    }
    for name in ["PROMPT", "PS1"] {
        run(
            "zsh",
            &format!("Env {name} 'custom: '\nWait+Prompt\nAssertText@0s 'custom: '"),
        )
        .unwrap();
    }
}

#[test]
fn nested_bash_and_leaving_it_are_waited_for() {
    run(
        "bash",
        r#"
        Type "bash --noprofile --norc"
        Enter
        Wait+Prompt
        Ctrl+D
        Wait+Prompt
        Type "echo level=$SHLVL"
        Enter
        Wait+Prompt
        "#,
    )
    .unwrap();
}

#[test]
fn a_full_screen_program_is_not_a_prompt() {
    let error = run(
        "bash",
        r#"
        Type "printf '\033[?1049hfull'; sleep 5"
        Enter
        Wait+Screen "full"
        Wait+Prompt@200ms
        "#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("a full-screen program is running"),
        "{error}"
    );
}

#[test]
fn a_program_without_markers_times_out_with_the_reason() {
    let error = run("sh -c 'printf \"> \"; sleep 5'", "Wait+Prompt@300ms")
        .unwrap_err()
        .to_string();
    assert!(error.contains("has not reported a prompt"), "{error}");
}

#[test]
fn a_shell_that_exits_ends_the_wait() {
    let error = run("bash", "Type 'exit 3'\nEnter\nWait+Prompt")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("exited with status 3 before returning to a prompt"),
        "{error}"
    );
}
