//! A `Set Shell` path is relative to the directory Betamax was run from.
//!
//! This test changes the process's current directory, so it is the only one in this file.
#![cfg(unix)]

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use betamax_core::{Runner, Tape};
use indoc::formatdoc;

#[test]
fn relative_shell_path_is_not_looked_up_on_path() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("relative-shell");
    // The same relative path also exists under a `PATH` entry, and must not be the one that runs.
    let on_path = root.join("on-path");
    for (base, output) in [(&root, "from:cwd"), (&on_path, "from:path")] {
        let bin = base.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let app = bin.join("app");
        fs::write(&app, format!("#!/bin/sh\necho {output}\nread line\n")).unwrap();
        fs::set_permissions(&app, Permissions::from_mode(0o755)).unwrap();
    }
    std::env::set_current_dir(&root).unwrap();

    let tape = Tape::parse(&formatdoc! {r#"
        Set Shell "bin/app"
        Env PATH "{on_path}:/usr/bin:/bin"
        Set Width 1200
        Set Height 240
        Set WaitTimeout 2s
        Wait+Screen /from:(cwd|path)/
        AssertText "from:cwd"
        "#,
        on_path = on_path.display(),
    })
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
}
