//! Runs the built `betamax new` and checks everything it prints and writes.
//!
//! The generated tape is compared with a committed snapshot, so a template change shows up in
//! review. After an intended change, update it with `cargo insta test --accept -p betamax`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Create an empty directory for one test.
fn work_dir(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("new-{test}"));
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Run `betamax` in `dir` and return its exit status, stdout, and stderr as one snapshot.
fn betamax(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_betamax"))
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C.UTF-8")
        .env_remove("RUST_LOG")
        .env_remove("BETAMAX_FAILURE_DIR")
        .output()
        .unwrap();
    format!(
        "exit status: {}\n--- stdout\n{}--- stderr\n{}",
        // Windows would print this as an exit code.
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// List the names of the files in `dir`.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Read `demo.tape` with its Betamax version masked, so a release does not change the snapshot.
///
/// On Windows this also swaps the lines for `cmd` with the ones for bash in the snapshot.
fn starter_tape(dir: &Path) -> String {
    let line = concat!(
        "\nBetamax ",
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".",
        env!("CARGO_PKG_VERSION_MINOR"),
        "\n"
    );
    let tape = fs::read_to_string(dir.join("demo.tape")).unwrap();
    assert!(tape.contains(line), "{tape}");
    let mut tape = tape.replacen(line, "\nBetamax [version]\n", 1);
    if cfg!(windows) {
        for (cmd, bash) in [
            ("\nRequire cmd\n", "\nRequire echo\n"),
            ("\nSet Shell \"cmd\"\n", "\nSet Shell \"bash\"\n"),
            (
                "\nType \"echo Welcome to Betamax!\"\n",
                "\nType \"echo 'Welcome to Betamax!'\"\n",
            ),
        ] {
            assert!(tape.contains(cmd), "{tape}");
            tape = tape.replacen(cmd, bash, 1);
        }
    }
    tape
}

#[test]
fn writes_the_starter_tape() {
    let dir = work_dir("writes");
    insta::assert_snapshot!(betamax(&dir, &["new", "demo.tape"]), @"
    exit status: 0
    --- stdout
    wrote demo.tape
    --- stderr
    ");
    assert_eq!(files(&dir), ["demo.tape"]);

    let tape = starter_tape(&dir);
    insta::assert_snapshot!("starter_tape", tape);
    // Insta ignores trailing newlines.
    assert!(tape.ends_with("Sleep 5s\n"));
}

#[test]
fn adds_a_missing_extension() {
    let dir = work_dir("extension");
    insta::assert_snapshot!(betamax(&dir, &["new", "demo"]), @"
    exit status: 0
    --- stdout
    wrote demo.tape
    --- stderr
    ");
    assert_eq!(files(&dir), ["demo.tape"]);

    // The same tape as `betamax new demo.tape`.
    let tape = starter_tape(&dir);
    insta::assert_snapshot!("starter_tape", tape);
}

#[test]
fn keeps_an_existing_tape() {
    let dir = work_dir("keeps");
    fs::write(dir.join("demo.tape"), "Type 'my edits'\n").unwrap();

    insta::assert_snapshot!(betamax(&dir, &["new", "demo.tape"]), @"
    exit status: 1
    --- stdout
    --- stderr
    Error: tape-exists (https://www.joshka.net/betamax/reference/diagnostics/#tape-exists)

      × demo.tape already exists; use --force to overwrite it
    ");
    // The check applies to the name with `.tape` added.
    insta::assert_snapshot!(betamax(&dir, &["new", "demo"]), @"
    exit status: 1
    --- stdout
    --- stderr
    Error: tape-exists (https://www.joshka.net/betamax/reference/diagnostics/#tape-exists)

      × demo.tape already exists; use --force to overwrite it
    ");

    assert_eq!(files(&dir), ["demo.tape"]);
    let tape = fs::read_to_string(dir.join("demo.tape")).unwrap();
    assert_eq!(tape, "Type 'my edits'\n");
}

#[test]
fn force_replaces_an_existing_tape() {
    let dir = work_dir("force");
    // Longer than the starter tape, so leftover contents would show.
    fs::write(dir.join("demo.tape"), "# my edits\n".repeat(2000)).unwrap();

    insta::assert_snapshot!(betamax(&dir, &["new", "--force", "demo.tape"]), @"
    exit status: 0
    --- stdout
    wrote demo.tape
    --- stderr
    ");
    let tape = starter_tape(&dir);
    insta::assert_snapshot!("starter_tape", tape);
}

#[test]
fn quotes_names_that_need_it() {
    let dir = work_dir("quotes");
    for (name, output) in [
        ("my demo", "Output 'my demo.gif'"),
        ("it's", r"Output 'it'\''s.gif'"),
        (r#"say "hi""#, r#"Output 'say "hi".gif'"#),
    ] {
        // Windows doesn't allow double quotes in file names.
        if cfg!(windows) && name.contains('"') {
            continue;
        }
        betamax(&dir, &["new", name]);
        let file = format!("{name}.tape");
        let tape = fs::read_to_string(dir.join(&file)).unwrap();
        assert!(tape.lines().any(|line| line == output), "{tape}");

        let validated = betamax(&dir, &["validate", "--strict", &file]);
        assert!(validated.starts_with("exit status: 0"), "{validated}");
    }
}

#[test]
fn starter_tape_validates_and_renders() {
    let dir = work_dir("renders");
    betamax(&dir, &["new", "my demo"]);

    insta::assert_snapshot!(betamax(&dir, &["validate", "--strict", "my demo.tape"]), @"
    exit status: 0
    --- stdout
    validated 1 tape file(s)
    --- stderr
    ");
    insta::assert_snapshot!(betamax(&dir, &["run", "--quiet", "my demo.tape"]), @"
    exit status: 0
    --- stdout
    --- stderr
    ");
    assert_eq!(files(&dir), ["my demo.gif", "my demo.tape"]);
    assert!(fs::read(dir.join("my demo.gif"))
        .unwrap()
        .starts_with(b"GIF89a"));
}
