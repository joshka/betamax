//! Warnings about GIFs that cannot hold a recording's colors.

use std::path::Path;
use std::sync::mpsc;

use betamax_core::tape::Tape;
use betamax_core::Runner;

/// Fill most of the screen with 1,200 different colors, write it as `name`, and return the run's
/// warnings.
fn warnings(name: &str, settings: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let tape = format!(
        r#"Output "{}"
Set Shell "bash"
Set Width 600
Set Height 400
Set FontSize 10
Set TypingSpeed 0
{settings}
Hide
Type "clear; for y in {{0..19}}; do for x in {{0..59}}; do printf '\e[48;2;%d;%d;%dm ' $((x*4)) $((y*12)) $((x*y*7%256)); done; printf '\e[0m\n'; done; echo done" Enter
# The typed command also contains `done`, but never alone on a row.
Wait+Screen@20s /(?m)^done$/
Show
Sleep 200ms
"#,
        path.display()
    );
    let (sender, receiver) = mpsc::channel();
    Runner::new()
        .with_warnings(move |warning| sender.send(warning.to_string()).unwrap())
        .run_artifacts(&Tape::parse(&tape).unwrap())
        .unwrap();
    receiver
        .try_iter()
        .map(|warning: String| warning.replace(&path.display().to_string(), "demo.gif"))
        .collect()
}

#[test]
fn banded_gif_warns_at_its_output() {
    let warnings = warnings("banded.gif", "");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let expected = "line 1: demo.gif needs more than GIF's 256 colors: up to ";
    assert!(warnings[0].starts_with(expected), "{warnings:?}");
}

#[test]
fn dithered_gif_does_not_warn() {
    assert_eq!(warnings("dithered.gif", "Set GifDither On"), [""; 0]);
}
