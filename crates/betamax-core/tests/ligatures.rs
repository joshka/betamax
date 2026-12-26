//! Which cells `ligatures` joins, and how joined shapes fit the grid.
//!
//! These use the bundled JetBrains Mono, so they need no installed fonts.
#![cfg(feature = "bundled-font")]

use betamax_core::ghostty::{
    CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, TerminalGrid, TerminalTheme,
    TextSettings,
};
use betamax_core::media::Frame;

const COLUMNS: u16 = 24;
const PADDING: u32 = 8;
const HIDE_CURSOR: &str = "\x1b[?25l";

fn text(ligatures: bool) -> TextSettings {
    TextSettings {
        padding: PADDING,
        ligatures,
        ..TextSettings::default()
    }
}

fn session(text: &TextSettings) -> GhosttySession {
    let canvas = PixelSize::new(
        u32::from(COLUMNS) * text.cell_width() + 2 * PADDING,
        2 * text.cell_height() + 2 * PADDING,
    );
    GhosttyFrameCapture
        .open(CaptureRequest {
            canvas,
            grid: TerminalGrid::new(COLUMNS, 2),
            text: text.clone(),
            theme: TerminalTheme::default(),
        })
        .unwrap()
}

fn render(text: &TextSettings, vt: &str) -> Frame {
    let mut terminal = session(text);
    terminal.write_vt(vt.as_bytes());
    terminal.capture_frame().unwrap()
}

/// Whether any cell of `vt` looks different with ligatures on.
fn joins(vt: &str) -> bool {
    render(&text(true), vt).pixels != render(&text(false), vt).pixels
}

/// The pixel columns of row 0 that differ from the background, relative to the grid.
fn ink_columns(frame: &Frame, settings: &TextSettings) -> Vec<u32> {
    let background = frame.pixels[..4].to_vec();
    (0..frame.width)
        .filter(|x| {
            (PADDING..PADDING + settings.cell_height()).any(|y| {
                let index = y as usize * frame.stride + *x as usize * 4;
                frame.pixels[index..index + 3]
                    .iter()
                    .zip(&background)
                    .any(|(a, b)| a.abs_diff(*b) > 40)
            })
        })
        .map(|x| x - PADDING)
        .collect()
}

/// Pixels of one column of cells in row 0.
fn cell(frame: &Frame, settings: &TextSettings, column: u32) -> Vec<u8> {
    let (width, height) = (settings.cell_width(), settings.cell_height());
    let left = ((PADDING + column * width) * 4) as usize;
    (PADDING..PADDING + height)
        .flat_map(|y| {
            let start = y as usize * frame.stride + left;
            frame.pixels[start..start + width as usize * 4].to_vec()
        })
        .collect()
}

#[test]
fn only_ligatures_change() {
    for joined in ["->", "=>", "==>", "!=", "===", "<=", "-->"] {
        assert!(joins(&format!("{HIDE_CURSOR}{joined}")), "{joined}");
    }
    for plain in [
        "The quick (brown) fox",
        "fi fl st = > a-b x+y",
        "┌─┐ 界 🙂 e\u{301} ❤️ é",
    ] {
        assert!(!joins(&format!("{HIDE_CURSOR}{plain}")), "{plain}");
    }
}

#[test]
fn text_style_splits_a_ligature_and_background_does_not() {
    for (left, right, expected) in [
        ("0", "0", true),
        ("44", "45", true),
        ("4", "0", true),
        ("1", "1", true),
        ("31", "32", false),
        ("1", "0", false),
        ("3", "0", false),
        ("2", "0", false),
        ("7", "0", false),
    ] {
        let vt = format!("{HIDE_CURSOR}\x1b[0;{left}m=\x1b[0;{right}m>\x1b[0m");
        assert_eq!(joins(&vt), expected, "SGR {left} then {right}");
    }
}

#[test]
fn rows_and_spaces_split_a_ligature() {
    assert!(!joins(&format!("{HIDE_CURSOR}= >")));
    let last = COLUMNS;
    assert!(!joins(&format!("{HIDE_CURSOR}\x1b[1;{last}H=>")));
}

/// The cell under the cursor stays plain and the cells beside it join without it, whether or not a
/// blinking cursor is drawn in the frame.
#[test]
fn cursor_splits_a_ligature() {
    // The same screen without the character under the cursor shows how the rest should join.
    for (column, rest) in [(1, " =>"), (2, "= >"), (3, "== ")] {
        let capture = |ligatures, screen: &str, drawn| {
            let mut terminal = session(&text(ligatures));
            terminal.write_vt(format!("{screen}\x1b[1;{column}H").as_bytes());
            terminal.capture_frame_with_cursor(drawn).unwrap()
        };
        for drawn in [true, false] {
            let frame = capture(true, "==>", drawn);
            let separate = capture(false, "==>", drawn);
            let rest = capture(true, rest, drawn);
            for cell_column in 0..3 {
                let expected = if cell_column + 1 == column {
                    &separate
                } else {
                    &rest
                };
                assert!(
                    cell(&frame, &text(true), cell_column)
                        == cell(expected, &text(true), cell_column),
                    "cell {cell_column} with the cursor in column {column}, drawn: {drawn}"
                );
            }
        }
    }
    // Beside the ligature, or hidden, the cursor leaves it whole.
    assert!(joins("==>"));
    assert!(joins(&format!("==>\x1b[1;2H{HIDE_CURSOR}")));
}

/// Joined bars start and end where the separate characters do, however wide the cells are.
#[test]
fn ligatures_line_up_with_their_cells() {
    for letter_spacing in [0.0, 1.0, 4.0, 20.0] {
        for operator in ["=>", "==>", "==="] {
            let settings = |ligatures| TextSettings {
                letter_spacing,
                ..text(ligatures)
            };
            let vt = format!("{HIDE_CURSOR}{operator}");
            let [separate, joined] = [false, true].map(|ligatures| {
                let settings = settings(ligatures);
                ink_columns(&render(&settings, &vt), &settings)
            });
            let cell_width = settings(true).cell_width();
            let context = format!("{operator} with LetterSpacing {letter_spacing}");
            // Side bearings stretch with the shape, so allow for that beyond a pixel of rounding.
            let slack = 1 + letter_spacing as u32 / 4;
            assert!(joined[0].abs_diff(separate[0]) <= slack, "{context}: start");
            let end = operator.len() as u32 * cell_width;
            let last = *joined.last().unwrap();
            assert!(last < end, "{context}: past the last cell");
            assert!(end - last <= 4 + slack, "{context}: short of the last cell");
            // The bars have no gaps where cells meet.
            assert_eq!(joined.len() as u32, last - joined[0] + 1, "{context}: gap");
        }
    }
}

/// More different runs than the renderer caches still draw correctly.
#[test]
fn many_different_runs_render_the_same() {
    let settings = text(true);
    let mut terminal = session(&settings);
    let screen = |number| format!("\x1b[H{HIDE_CURSOR}{number:05}=>");
    for number in 0..5000 {
        terminal.write_vt(screen(number).as_bytes());
        terminal.capture_frame().unwrap();
    }
    for number in [4999, 0] {
        terminal.write_vt(screen(number).as_bytes());
        let frame = terminal.capture_frame().unwrap();
        assert!(frame.pixels == render(&settings, &screen(number)).pixels);
    }
}
