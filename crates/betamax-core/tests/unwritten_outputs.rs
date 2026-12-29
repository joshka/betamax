//! A failed run keeps earlier files and says which outputs it did not write.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use betamax_core::{Runner, Tape};
use serde_json::{json, Value};

const SETUP: &str = "Set Shell \"bash\"\nSet TypingSpeed 0\n";

fn directory(name: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("unwritten/{name}-{stamp}"));
    fs::create_dir_all(&path).unwrap();
    path
}

/// Run `source` with `$DIR` replaced by `directory` and return the error text.
fn fail(directory: &Path, source: &str) -> String {
    let source = format!("{SETUP}{source}").replace("$DIR", directory.to_str().unwrap());
    Runner::new()
        .with_failure_dir(directory.join("failures"))
        .run_artifacts(&Tape::parse(&source).unwrap())
        .unwrap_err()
        .to_string()
}

#[test]
fn failed_command_separates_old_files_from_missing_ones() {
    let dir = directory("command");
    fs::create_dir(dir.join("frames")).unwrap();
    fs::create_dir(dir.join("empty")).unwrap();
    for file in ["old.gif", "frames/00000.png", "early.png", "late.json"] {
        fs::write(dir.join(file), "earlier run").unwrap();
    }
    let error = fail(
        &dir,
        r#"
Output "$DIR/old.gif"
Output "$DIR/new.png"
Output "$DIR/frames"
Output "$DIR/empty"
Screenshot "$DIR/early.png"
Wait+Screen@100ms "never appears"
State "$DIR/late.json"
"#,
    );

    let path = |file: &str| format!("{}/{file}", dir.display());
    let stale = [path("old.gif"), path("frames"), path("late.json")];
    let missing = [path("new.png"), path("empty")];
    let (_, bundle) = error.split_once("\nfailure bundle: ").unwrap();
    assert!(
        error.ends_with(&format!(
            "\nthese files were not updated and show an earlier run: {}\nthese files were not created: {}\nfailure bundle: {bundle}",
            stale.join(", "),
            missing.join(", "),
        )),
        "{error}"
    );
    assert_eq!(fs::read(dir.join("old.gif")).unwrap(), b"earlier run");
    assert_ne!(fs::read(dir.join("early.png")).unwrap(), b"earlier run");

    let report: Value =
        serde_json::from_slice(&fs::read(Path::new(bundle).join("report.json")).unwrap()).unwrap();
    assert_eq!(
        report["unwritten_outputs"],
        json!({"stale": stale, "missing": missing})
    );
    let text = fs::read_to_string(Path::new(bundle).join("report.txt")).unwrap();
    assert!(
        text.contains("\nNot written by this run:\n  these files"),
        "{text}"
    );
}

#[test]
fn failed_write_lists_the_outputs_after_it() {
    let dir = directory("write");
    fs::write(dir.join("blocker"), "a file, not a directory").unwrap();
    fs::write(dir.join("old.gif"), "earlier run").unwrap();
    // PNGs are written before states and GIFs, so only the PNG belongs to this run.
    let error = fail(
        &dir,
        r#"
Output "$DIR/done.png"
Output "$DIR/blocker/state.json"
Output "$DIR/old.gif"
"#,
    );
    assert!(dir.join("done.png").is_file());
    assert!(!error.contains("done.png"), "{error}");
    assert!(!error.contains("failure bundle"), "{error}");
    assert!(
        error.ends_with(&format!(
            "\nthese files were not updated and show an earlier run: {}\nthese files were not created: {}",
            format_args!("{}/old.gif", dir.display()),
            format_args!("{}/blocker/state.json", dir.display()),
        )),
        "{error}"
    );
}

#[test]
fn tape_without_outputs_adds_nothing() {
    let dir = directory("none");
    let error = fail(&dir, "Wait+Screen@100ms \"never appears\"\n");
    // The checkout's own path may contain "outputs", so look at how each line starts.
    let lines: Vec<_> = error.lines().collect();
    assert_eq!(lines.len(), 2, "{error}");
    assert!(lines[1].starts_with("failure bundle: "), "{error}");
}
