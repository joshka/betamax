//! Frames that repaint only dirty rows match a frame rendered from scratch, pixel for pixel.

use betamax_core::ghostty::{
    CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, TerminalGrid, TerminalTheme,
    TextSettings,
};

const COLUMNS: u16 = 40;
const ROWS: u16 = 12;

fn session(text: TextSettings) -> GhosttySession {
    let canvas = PixelSize::new(
        u32::from(COLUMNS) * text.cell_width() + 2 * text.padding,
        u32::from(ROWS) * text.cell_height() + 2 * text.padding,
    );
    GhosttyFrameCapture
        .open(CaptureRequest {
            canvas,
            grid: TerminalGrid::new(COLUMNS, ROWS),
            text,
            theme: TerminalTheme::default(),
        })
        .unwrap()
}

/// Each step is rendered incrementally by one session and from scratch by a fresh session that
/// replays everything so far. Steps cover sprites that overhang neighboring rows, styled and
/// wide text, erasing, scrolling, cursor moves, and color changes.
#[test]
fn incremental_frames_match_full_renders() {
    let steps: &[&[u8]] = &[
        b"\x1b[2J\x1b[Hplain text\r\n\x1b[1;31mbold red\x1b[0m \x1b[3;38;2;10;200;90mitalic\x1b[0m",
        "\x1b[4;1H╱╲╱╲ ▀▄█ ┌─┐ 界 🙂 ".as_bytes(),
        b"\x1b[5;3H\x1b[44mbackground\x1b[0m\x1b[2;1H\x1b[K",
        "\x1b[4;2H\x1b[2m╲╱\x1b[0m".as_bytes(),
        b"\x1b[12;1H\r\nscrolled\r\nagain",
        b"\x1b]4;1;rgb:ff/80/00\x07\x1b[6;1H\x1b[31mrecolored",
        b"\x1b]11;#fafafc\x1b\\\x1b[7;1H\x1b[48;2;250;250;252mnew background\x1b[0m",
        b"\x1b[?25l\x1b[8;8Hhidden cursor",
    ];
    assert_incremental_matches_full(&TextSettings::default(), steps);
}

/// A block cursor redraws the text under it. Moving on must restore that text, and the row it moves
/// to may be one that this frame does not repaint.
#[test]
fn moving_a_block_cursor_restores_the_text_it_covered() {
    let steps: &[&[u8]] = &[
        "\x1b[2 q\x1b[Hfirst g\u{301}\r\n\x1b[4:3;31mstyled\x1b[0m 界🙂\r\n╱╲ last\x1b[H"
            .as_bytes(),
        b"\x1b[1;3H",
        b"\x1b[2;2H",
        b"\x1b[2;8H",
        b"\x1b[2;9H",
        b"\x1b[2;11H",
        b"\x1b[3;1H",
        b"\x1b]12;#e0b040\x1b\\",
        b"\x1b[6 q",
        b"\x1b[2 q\x1b[12;1H",
    ];
    assert_incremental_matches_full(&TextSettings::default(), steps);
}

/// Changing one row clears the ink its neighbors' neighbors hang into the repainted band, and must
/// not draw the band's own ink twice where it hangs out. Dense rows of tall glyphs, descenders, and
/// underscores leave ink at every row edge, including in the padding above and below the grid.
#[test]
fn changing_one_row_keeps_ink_at_every_row_edge() {
    let mut steps = vec![(1..=ROWS)
        .map(|row| format!("\x1b[{row};1HgjpqyÅ|_{{}}É@/\\╱╲"))
        .collect::<String>()];
    steps.extend((1..=ROWS).map(|row| format!("\x1b[{row};1Hchanged ÅÉgjpqy_|")));
    let steps: Vec<_> = steps.iter().map(String::as_bytes).collect();
    let default = TextSettings::default();
    assert_incremental_matches_full(&default, &steps);
    // Glyphs taller than their rows reach past the next row.
    let tight = TextSettings {
        line_height: default.line_height / 2.0,
        ..default
    };
    assert_incremental_matches_full(&tight, &steps);
}

/// A ligature is repainted whole when one of its cells changes, and when the cursor moves onto or
/// off it, which changes no cell.
#[test]
fn changing_part_of_a_ligature_repaints_all_of_it() {
    let steps: &[&[u8]] = &[
        b"a ==> b != c\r\n--> x",
        b"\x1b[1;4H",
        b"\x1b[1;3H",
        b"\x1b[2;2H",
        b"\x1b[?25l",
        b"\x1b[?25h",
        b"\x1b[1;4H=",
        b"\x1b[1;5H\x1b[31m>\x1b[0m",
        b"\x1b[1;1H\x1b[K=>",
    ];
    let text = TextSettings {
        ligatures: true,
        ..TextSettings::default()
    };
    assert_incremental_matches_full(&text, steps);
}

fn assert_incremental_matches_full(text: &TextSettings, steps: &[&[u8]]) {
    let mut incremental = session(text.clone());
    let mut so_far = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        incremental.write_vt(step);
        so_far.extend_from_slice(step);
        let mut full = session(text.clone());
        full.write_vt(&so_far);
        let (actual, expected) = (
            incremental.capture_frame().unwrap(),
            full.capture_frame().unwrap(),
        );
        assert!(
            actual.pixels == expected.pixels,
            "step {index}: incremental frame differs from a full render"
        );
    }
}
