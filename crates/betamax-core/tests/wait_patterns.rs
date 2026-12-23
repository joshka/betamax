//! Wait regexes reach the terminal as waits, not as key presses.

use betamax_core::{Runner, Tape};

/// Run `commands` in bash after it prints `v1.23 ready` following a short delay.
fn run_after_delayed_version(commands: &str) {
    let tape = Tape::parse(&format!(
        r#"
        Set Shell "bash"
        Set Width 800
        Set Height 240
        Set TypingSpeed 0ms
        Set WaitTimeout 2s
        Hide
        Type "sleep 0.3; printf 'v%s.%s %s\n' 1 23 ready"
        Enter
        {commands}
        "#
    ))
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}

#[test]
fn wait_regex_with_plus_waits_without_typing() {
    // `+` once turned `/v[0-9]+\.[0-9]+/` into the key `/`, which landed on the prompt.
    run_after_delayed_version(
        r#"
        Wait+Screen "/v[0-9]+\.[0-9]+/"
        Wait+Line
        AssertText "v1.23"
        AssertAbsent "/"
        "#,
    );
}

#[test]
fn unquoted_wait_regex_keeps_spaces() {
    // Shell-style splitting once ended this regex at the space and rejected `ready/`.
    run_after_delayed_version(
        r#"
        Wait+Screen /v[0-9]+\.[0-9]+ ready/
        AssertText "v1.23 ready"
        "#,
    );
}

#[test]
fn wait_screen_regex_anchors_to_row_end() {
    // Rows were once matched only with their padding, so `$` came after the blanks.
    run_after_delayed_version(
        r#"
        Wait+Screen /(?m)^v1\.23 ready$/
        AssertText "v1.23 ready"
        "#,
    );
}

#[test]
fn quoted_key_name_is_waited_for() {
    // A quoted key name once ended the wait's argument list and was pressed instead.
    let tape = Tape::parse(
        r#"
        Set Shell "bash"
        Set Width 800
        Set Height 240
        Set TypingSpeed 0ms
        Set WaitTimeout 2s
        Hide
        Type "sleep 0.3; printf 'press %s or %s\n' En''ter q"
        Enter
        Wait+Screen "Enter"
        Type "echo typed" "q"
        AssertText "echo typed q"
        "#,
    )
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}
