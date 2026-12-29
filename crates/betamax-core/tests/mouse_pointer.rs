//! The mouse pointer decorates recordings without changing what the program or the tape sees.

use std::fs;
use std::path::{Path, PathBuf};

use betamax_core::{Runner, Tape};
use indoc::formatdoc;

/// The default marker color, which nothing else in these frames uses.
const AMBER: [u8; 3] = [0xff, 0xa6, 0x1a];

#[test]
fn pointer_changes_recordings_but_not_the_terminal_or_plain_screenshots() {
    let ring = record("ring", "Set MousePointer Ring");
    let off = record("off", "Set MousePointer Off");

    // The state lists every event the program decoded.
    assert_eq!(read(&ring, "state.json"), read(&off, "state.json"));
    assert_eq!(read(&ring, "plain.png"), read(&off, "plain.png"));
    assert_eq!(read(&ring, "final.png"), read(&off, "final.png"));

    assert!(frames(&ring).iter().any(|frame| has_marker(frame)));
    assert!(!frames(&off).iter().any(|frame| has_marker(frame)));
    assert!(!has_marker(&ring.join("plain.png")));

    // Taken while hidden, and with the pointer off, the click is still drawn the same way.
    assert!(has_marker(&ring.join("pointer.png")));
    assert_eq!(read(&ring, "pointer.png"), read(&off, "pointer.png"));
}

#[test]
fn pointer_settings_apply_from_their_position() {
    let root = record(
        "midway",
        "Set MousePointer Off\nSet MousePointerColor \"#00ff00\"",
    );
    assert!(!frames(&root).iter().any(|frame| has_marker(frame)));

    let root = run(
        "switched",
        r##"
        MouseClick 8 4
        Wait+Screen "mouse up left 8 4 none"
        Sleep 500ms
        Set MousePointer Off
        Sleep 100ms
        MouseClick 9 4
        Wait+Screen "mouse up left 9 4 none"
        Set MousePointer Disc
        Set MousePointerColor "#00ff00"
        MouseClick 10 4
        Wait+Screen "mouse up left 10 4 none"
        "##,
    );
    let frames = frames(&root);
    let last_amber = frames.iter().rposition(|frame| has_marker(frame));
    let first_green = frames.iter().position(|frame| has_green(frame));
    assert!(last_amber.unwrap() < first_green.unwrap());
}

/// Click once while recording, then once while hidden.
fn record(name: &str, settings: &str) -> PathBuf {
    let root = output_dir(name);
    let dir = root.display();
    run(
        name,
        &formatdoc! {r#"
            MouseMove 12 6 duration: 200ms
            MouseClick
            Wait+Screen "mouse up left 12 6 none"
            Screenshot '{dir}/plain.png'
            Sleep 500ms
            Hide
            MouseClick 20 3
            Wait+Screen "mouse up left 20 3 none"
            Screenshot+Mouse '{dir}/pointer.png'
            State '{dir}/state.json'
        "#}
        .replace("MouseMove 12 6 d", &format!("{settings}\nMouseMove 12 6 d")),
    )
}

fn run(name: &str, commands: &str) -> PathBuf {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/terminal_events.py");
    let root = output_dir(name);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let tape = Tape::parse(&formatdoc! {r#"
        Output '{dir}/frames'
        Output '{dir}/final.png'
        Set Shell "python3 {fixture}"
        Set Preset Bare
        Set Width 600
        Set Height 400
        Set CursorBlink false
        Set WaitTimeout 5s
        Hide
        Wait+Screen "ready"
        Show
        {commands}
        "#,
        dir = root.display(),
        fixture = fixture.display(),
    })
    .unwrap();
    Runner::new().run_artifacts(&tape).unwrap();
    root
}

fn output_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/mouse-pointer")
        .join(name)
}

fn read(root: &Path, name: &str) -> Vec<u8> {
    fs::read(root.join(name)).unwrap()
}

fn frames(root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(root.join("frames"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "png"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    paths
}

fn has_marker(path: &Path) -> bool {
    has_color(path, AMBER)
}

fn has_green(path: &Path) -> bool {
    // A disc is translucent, so look for a clearly green pixel rather than an exact one.
    image::open(path)
        .unwrap()
        .to_rgb8()
        .pixels()
        .any(|pixel| pixel[1] > 120 && pixel[0] < 60 && pixel[2] < 90)
}

fn has_color(path: &Path, color: [u8; 3]) -> bool {
    image::open(path)
        .unwrap()
        .to_rgb8()
        .pixels()
        .any(|pixel| pixel.0 == color)
}
