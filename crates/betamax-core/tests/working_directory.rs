//! The tape shell starts in the directory Betamax was run from.

use std::path::PathBuf;

use betamax_core::{Runner, Tape};
use indoc::formatdoc;

#[test]
fn shell_starts_in_current_directory() {
    // Cargo runs integration tests from the package root.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let (pwd, expected) = if cfg!(windows) {
        // Git Bash calls `C:\\dir` `/c/dir`, or `C:/dir` with this option.
        ("pwd -W", root.display().to_string().replace('\\', "/"))
    } else {
        let root = root.canonicalize().unwrap();
        ("pwd -P", root.display().to_string())
    };
    let tape = Tape::parse(&formatdoc! {r#"
        Set Shell "bash"
        Set Width 1200
        Set Height 240
        Set TypingSpeed 0ms
        Set WaitTimeout 2s
        Hide
        Type '[ "$({pwd})" = "{expected}" ] && cwd=same || cwd=different; echo "cwd:$cwd"'
        Enter
        Wait+Screen /cwd:(same|different)/
        AssertText "cwd:same"
        "#,
    })
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}
