//! A tape run without a locale still handles UTF-8 text.
//!
//! This test changes the process environment, so it is the only one in this file.
#![cfg(unix)]

use betamax_core::{Runner, Tape};
use indoc::indoc;

#[test]
fn missing_locale_defaults_to_utf8() {
    for name in ["LC_ALL", "LC_CTYPE", "LANG"] {
        std::env::remove_var(name);
    }

    let charmap = indoc! {r#"
        Set Width 1200
        Set Height 240
        Set TypingSpeed 0ms
        Set WaitTimeout 2s
        Type 'echo "charmap:$(locale charmap)"'
        Enter
        Wait+Screen /charmap:[A-Z]/
    "#};
    let tape = Tape::parse(&format!("{charmap}AssertText \"charmap:UTF-8\"")).unwrap();
    Runner::new().run_artifacts(&tape).unwrap();

    // `Env LANG ""` restores a shell without a locale.
    let tape = Tape::parse(&format!(
        "Env LANG \"\"\n{charmap}AssertAbsent@100ms \"charmap:UTF-8\""
    ))
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}
