//! Which terminal library warnings `betamax run` prints.

use std::fs;
use std::path::Path;
use std::process::Command;

/// Run a tape that prints `sequence` and return what `betamax run --quiet` wrote to stderr.
fn stderr(name: &str, sequence: &str, log: Option<&str>) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("terminal-warnings-{name}"));
    fs::create_dir_all(&dir).unwrap();
    let tape = format!(
        r#"
Set Shell "bash"
Set TypingSpeed 0
Type "printf '{sequence}done-%s' ok" Enter
Wait+Screen "done-ok"
"#
    );
    fs::write(dir.join("demo.tape"), tape).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_betamax"));
    command
        .args(["run", "--quiet", "demo.tape"])
        .current_dir(&dir)
        .env("NO_COLOR", "1")
        .env_remove("RUST_LOG");
    if let Some(log) = log {
        command.env("RUST_LOG", log);
    }
    let output = command.output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    stderr
}

/// macOS's own bash sets mode 1034 whenever it starts, so this must not depend on the shell.
#[test]
fn unsupported_mode_is_logged_only_on_request() {
    assert_eq!(stderr("mode", r"\033[?1034h", None), "");
    let logged = stderr("mode-logged", r"\033[?1034h", Some("qwertty_term_vt=info"));
    assert!(logged.contains("unimplemented mode: 1034"), "{logged}");
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the console host in Windows handles some sequences itself"
)]
fn malformed_sequence_still_warns() {
    let stderr = stderr("malformed", r"\033[1;2K", None);
    assert!(stderr.contains("invalid erase line command"), "{stderr}");
}
