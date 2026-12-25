//! Colors a program sets with OSC 4, 10, 11, and 12 render as they do in a terminal.

use betamax_core::ghostty::{
    CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, TerminalGrid, TerminalTheme,
    TextSettings,
};
use betamax_core::media::Frame;

const COLUMNS: u16 = 10;
const ROWS: u16 = 3;
const PADDING: u32 = 4;
const THEME: &str = r##"{"background":"#102040","foreground":"#e0d0c0","red":"#902030"}"##;
const THEME_BACKGROUND: [u8; 4] = [0x10, 0x20, 0x40, 255];
const THEME_FOREGROUND: [u8; 4] = [0xe0, 0xd0, 0xc0, 255];
const THEME_RED: [u8; 4] = [0x90, 0x20, 0x30, 255];
const LIGHT: [u8; 4] = [0xfa, 0xfa, 0xfc, 255];

fn session() -> GhosttySession {
    let text = TextSettings {
        padding: PADDING,
        ..TextSettings::default()
    };
    let canvas = PixelSize::new(
        u32::from(COLUMNS) * text.cell_width() + 2 * PADDING,
        u32::from(ROWS) * text.cell_height() + 2 * PADDING,
    );
    GhosttyFrameCapture
        .open(CaptureRequest {
            canvas,
            grid: TerminalGrid::new(COLUMNS, ROWS),
            text,
            theme: TerminalTheme::from_name(THEME).unwrap(),
        })
        .unwrap()
}

fn render(vt: &str) -> Frame {
    let mut session = session();
    session.write_vt(vt.as_bytes());
    session.capture_frame_with_cursor(false).unwrap()
}

/// The pixel in the middle of a cell, which a space or full block fills with one color.
fn cell(frame: &Frame, column: u32, row: u32) -> [u8; 4] {
    let text = TextSettings::default();
    pixel(
        frame,
        PADDING + column * text.cell_width() + text.cell_width() / 2,
        PADDING + row * text.cell_height() + text.cell_height() / 2,
    )
}

fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let start = ((y * frame.width + x) * 4) as usize;
    frame.pixels[start..start + 4].try_into().unwrap()
}

#[test]
fn background_set_by_a_program_fills_the_screen() {
    let frame = render("\x1b]11;#fafafc\x1b\\\x1b[48;2;250;250;252m \x1b[48;2;250;0;252m ");
    assert_eq!(cell(&frame, 0, 0), LIGHT, "cell painted in the same color");
    assert_eq!(cell(&frame, 1, 0), [250, 0, 252, 255], "another color");
    assert_eq!(cell(&frame, 5, 1), LIGHT, "cell with no color of its own");
    assert_eq!(pixel(&frame, 0, 0), LIGHT, "padding");
}

#[test]
fn foreground_set_by_a_program_colors_text() {
    let frame = render("\x1b]10;#fafafc\x1b\\█\x1b[38;2;250;250;252m█");
    assert_eq!(cell(&frame, 0, 0), LIGHT, "default foreground");
    assert_eq!(cell(&frame, 1, 0), LIGHT, "explicit foreground");
}

#[test]
fn palette_entry_set_by_a_program_colors_ansi_and_truecolor_cells() {
    let frame = render("\x1b]4;1;#fafafc\x1b\\\x1b[41m \x1b[48;2;250;250;252m ");
    assert_eq!(cell(&frame, 0, 0), LIGHT, "ANSI red");
    assert_eq!(cell(&frame, 1, 0), LIGHT, "explicit color");
}

#[test]
fn cursor_color_set_by_a_program_colors_the_cursor() {
    // The same color as the background, so only the cursor's own color can be right.
    let mut session = session();
    session.write_vt(b"\x1b]11;#fafafc\x1b\\\x1b]12;#fafafc\x1b\\");
    let frame = session.capture_frame_with_cursor(true).unwrap();
    assert_eq!(cell(&frame, 0, 0), LIGHT);
}

#[test]
fn resetting_colors_restores_the_theme() {
    let frame = render(concat!(
        "\x1b]11;#fafafc\x1b\\\x1b]10;#010203\x1b\\\x1b]4;1;#fafafc\x1b\\",
        "\x1b]111\x1b\\\x1b]110\x1b\\\x1b]104;1\x1b\\",
        " █\x1b[41m ",
    ));
    assert_eq!(cell(&frame, 0, 0), THEME_BACKGROUND);
    assert_eq!(cell(&frame, 1, 0), THEME_FOREGROUND);
    assert_eq!(cell(&frame, 2, 0), THEME_RED);
    assert_eq!(pixel(&frame, 0, 0), THEME_BACKGROUND);
}

/// DECSCNM (`CSI ? 5 h`) swaps the default colors for the whole screen.
#[test]
fn reverse_video_swaps_the_default_colors() {
    let frame = render("\x1b[?5h █");
    assert_eq!(cell(&frame, 0, 0), THEME_FOREGROUND);
    assert_eq!(cell(&frame, 1, 0), THEME_BACKGROUND);
}

#[test]
fn terminal_state_reports_the_colors_a_program_set() {
    let mut session = session();
    session.write_vt(b"\x1b]11;#fafafc\x1b\\\x1b]10;#010203\x1b\\plain");
    let state = session.terminal_state().unwrap();
    assert_eq!(state.default_style.bg.as_deref(), Some("#fafafc"));
    assert_eq!(state.default_style.fg.as_deref(), Some("#010203"));
    assert!(state.styles.is_empty(), "plain text uses the default style");
}
