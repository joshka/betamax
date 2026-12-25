//! Diagnostic codes in CLI output and in the website's reference.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use betamax_core::DiagnosticCode;

/// Printed codes link to a heading, so each needs one, and a misspelled heading breaks its link.
///
/// A code that is no longer reported keeps its entry, because older releases still link to it. Add
/// its name to `RETIRED` when removing it.
#[test]
fn every_code_has_a_docs_entry() {
    const RETIRED: &[&str] = &[];

    let page = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../site/src/content/docs/reference/diagnostics.mdx");
    let page = fs::read_to_string(page).unwrap();
    let documented: Vec<_> = page
        .lines()
        .filter_map(|line| line.strip_prefix("### `")?.strip_suffix('`'))
        .collect();
    let unique: BTreeSet<_> = documented.iter().copied().collect();
    assert_eq!(unique.len(), documented.len(), "a code is documented twice");

    let codes = DiagnosticCode::ALL.iter().map(|code| code.as_str());
    let expected: BTreeSet<_> = codes.chain(RETIRED.iter().copied()).collect();
    assert_eq!(
        unique, expected,
        "documented codes (left) and codes (right)"
    );
}

#[test]
fn validate_prints_the_code() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diagnostic-codes");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("demo.tape"), "Type \"hi\"\nSet Width 900\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_betamax"))
        .args(["validate", "demo.tape"])
        .current_dir(&dir)
        .env("FORCE_HYPERLINK", "0")
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        stderr,
        "\x1b[33mwarning[late-setting]\x1b[0m: demo.tape: line 2: `Set Width` after runtime \
         commands is ignored; move it above the first runtime command\n"
    );
}

#[test]
fn tape_errors_print_the_code_and_its_docs_link() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diagnostic-codes-errors");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("inner.tape"), "Typ \"hi\"\n").unwrap();
    for (name, source, code) in [
        ("sourced", "Source inner.tape", "unknown-command"),
        ("version", "Betamax 999.0\nBogus", "betamax-too-old"),
        ("setting", "Set Width wide\nEnter", "invalid-setting"),
        ("theme", "Set Theme '{bad'\nEnter", "invalid-theme"),
    ] {
        let tape = format!("{name}.tape");
        fs::write(dir.join(&tape), source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_betamax"))
            .args(["run", "--quiet", &tape])
            .current_dir(&dir)
            .env("FORCE_HYPERLINK", "0")
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success(), "{stderr}");
        let expected =
            format!("Error: {code} (https://www.joshka.net/betamax/reference/diagnostics/#{code})");
        assert!(stderr.starts_with(&expected), "{stderr}");
    }
}

#[test]
fn validate_and_run_name_the_line_of_a_bad_setting() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diagnostic-codes-settings");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("style.tape"), "\nSet Height tall\n").unwrap();
    for (name, source, message) in [
        (
            "type",
            "Output a.gif\nSet Width wide",
            "line 2: Set Width expects number",
        ),
        ("name", "Output a.gif\nSet Colour red", "line 2: betamax "),
        (
            "preset",
            "Output a.gif\nSet Preset Bear",
            "line 2: unknown Preset `Bear`",
        ),
        (
            "theme",
            "Output a.gif\nSet Theme Drakula",
            "line 2: theme was not found",
        ),
        (
            "json",
            "Output a.gif\nSet Theme '{bad'",
            "line 2: invalid theme JSON: ",
        ),
        ("late", "Enter\nSet TypingSpeed fast", "line 2: "),
        (
            "conflict",
            "Set Width 900\nSet Columns 80",
            "line 2: cannot set both Width and Columns",
        ),
        ("sourced", "Source style.tape", "style.tape line 2"),
    ] {
        let tape = format!("{name}.tape");
        fs::write(dir.join(&tape), source).unwrap();
        for command in ["validate", "run"] {
            let output = Command::new(env!("CARGO_BIN_EXE_betamax"))
                .args([command, &tape])
                .current_dir(&dir)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(!output.status.success(), "{command} {name}: {stderr}");
            assert!(stderr.contains(message), "{command} {name}: {stderr}");
        }
    }
}

#[test]
fn validate_does_not_open_margin_images() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diagnostic-codes-image");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("image.tape"), "Set MarginFill missing.png\n").unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_betamax"))
        .args(["validate", "image.tape"])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn cli_and_output_errors_print_a_code() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diagnostic-codes-cli");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("exists.tape"), "Set Width 900\n").unwrap();
    fs::write(dir.join("extension.tape"), "Output demo.mov\n").unwrap();
    for (args, code) in [
        (&["run", "-q", "missing.tape"][..], "tape-unreadable"),
        (&["run", "-q", "extension.tape"], "unsupported-output"),
        (&["run", "--publish", "exists.tape"], "publish-unsupported"),
        (&["validate", "missing.tape"], "tape-unreadable"),
        (&["validate", "missing-*.tape"], "no-tapes-matched"),
        (&["validate", "[.tape"], "no-tapes-matched"),
        (&["new", "exists"], "tape-exists"),
        (&["new", "missing/demo"], "output-write-failed"),
        (&["new", ".."], "invalid-tape-name"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_betamax"))
            .args(args)
            .current_dir(&dir)
            .env("FORCE_HYPERLINK", "0")
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success(), "{args:?}: {stderr}");
        assert!(
            stderr.starts_with(&format!("Error: {code} (https://")),
            "{args:?}: {stderr}"
        );
    }
}
