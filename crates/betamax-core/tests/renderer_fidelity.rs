//! Controlled VT acceptance fixtures. See docs/renderer-fidelity.md for scope and diagnostics.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use betamax_core::ghostty::{
    CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, StateSpan, TerminalGrid,
    TerminalState, TerminalTheme, TextSettings,
};
use betamax_core::media::{write_gif, write_png, Frame};
use betamax_core::TerminalSession;
use image::codecs::gif::GifDecoder;
use image::AnimationDecoder;

const COLUMNS: u16 = 32;
const ROWS: u16 = 10;
const CELL_WIDTH: u32 = 12;
const CELL_HEIGHT: u32 = 24;
const PADDING: u32 = 4;
const BACKGROUND: [u8; 4] = [16, 32, 64, 255];
const CURSOR: [u8; 4] = [0, 122, 204, 255];
const SELECTION: [u8; 4] = [40, 70, 100, 255];

// A hand-authored Ratatui-style file picker: border, tabs, selected row, details, footer.
// Explicit cursor addressing matches a full-screen app without a shell or application dependency.
const LAYOUT: &str = concat!(
    "\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H",
    "┌──────────────────────────────┐",
    "\x1b[2;1H│ Files | Preview              │",
    "\x1b[3;1H├──────────────────────────────┤",
    "\x1b[4;1H│ src/                         │",
    "\x1b[5;1H│\x1b[38;2;240;220;180;48;2;40;70;100m > main.rs                    \x1b[0m│",
    "\x1b[6;1H│ Cargo.toml                   │",
    "\x1b[7;1H│                              │",
    "\x1b[8;1H│ 2 files                      │",
    "\x1b[9;1H├──────────────────────────────┤",
    "\x1b[10;1H└─ q:quit ─────────────────────┘",
);

const UNICODE: &str = "\x1b[?25l\x1b[H界X\x1b[2;1He\u{301}X\x1b[3;1HéX\x1b[4;1HeX\x1b[5;3HX";

/// Compare faint output to independently specified RGB controls, including antialiased glyphs.
#[test]
fn faint_halves_resolved_contrast_without_changing_backgrounds() {
    for (name, theme) in [
        ("dark", TerminalTheme::default()),
        (
            "light",
            TerminalTheme::from_name(
                r##"{"background":"#f0e8d8","foreground":"#203040","red":"#902030"}"##,
            )
            .unwrap(),
        ),
    ] {
        let fg = theme.foreground;
        let bg = theme.background;
        let red = theme.palette[1];
        let mut terminal = session_with_theme(theme);
        for (label, sgr, foreground, background) in [
            ("default", "", [fg.r, fg.g, fg.b], [bg.r, bg.g, bg.b]),
            ("ansi", "31", [red.r, red.g, red.b], [bg.r, bg.g, bg.b]),
            ("inverse", "7", [bg.r, bg.g, bg.b], [fg.r, fg.g, fg.b]),
            (
                "truecolor",
                "38;2;210;170;130;48;2;30;60;90",
                [210, 170, 130],
                [30, 60, 90],
            ),
            (
                "truecolor-inverse",
                "38;2;210;170;130;48;2;30;60;90;7",
                [30, 60, 90],
                [210, 170, 130],
            ),
        ] {
            for modifiers in ["", "1;3"] {
                let mut render = |style: &str, checkpoint_name: &str| {
                    let style = style
                        .split(';')
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(";");
                    let vt = format!("\x1b[?25l\x1b[0m\x1b[2J\x1b[H\x1b[{style}mM 界─ █\x1b[0mX");
                    terminal.write_vt(vt.as_bytes());
                    checkpoint(&mut terminal, checkpoint_name).0
                };
                let prefix = format!("faint-{name}-{label}-{modifiers}");
                let plain = render(&format!("{sgr};{modifiers}"), &format!("{prefix}-plain"));
                let faint = render(&format!("{sgr};{modifiers};2"), &format!("{prefix}-dim"));
                let dim = std::array::from_fn::<_, 3, _>(|i| {
                    (u16::from(foreground[i]) * 128 + u16::from(background[i]) * 127) / 255
                });
                let [r, g, b] = dim;
                let [br, bg, bb] = background;
                let control = render(
                    &format!("{modifiers};38;2;{r};{g};{b};48;2;{br};{bg};{bb}"),
                    &format!("{prefix}-control"),
                );
                assert!(plain.pixels != faint.pixels, "{prefix} must change pixels");
                // Italic overhang outside these cells blends with a different background,
                // so a preblended RGB control is only equivalent inside the styled region.
                for y in PADDING..PADDING + CELL_HEIGHT {
                    for x in PADDING..PADDING + 7 * CELL_WIDTH {
                        let actual = pixel(&faint, x, y);
                        let expected = pixel(&control, x, y);
                        assert!(
                            actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2),
                            "{prefix} at ({x}, {y}): {actual:?} vs {expected:?}"
                        );
                    }
                }
                // Empty space retains its background; the cell after SGR 0 stays unchanged.
                assert_eq!(
                    pixel(&faint, PADDING + CELL_WIDTH, PADDING),
                    [br, bg, bb, 255]
                );
                assert_eq!(cell(&faint, 7, 0), cell(&plain, 7, 0));
            }
        }
    }
}

#[test]
fn faint_decorations_use_foreground_opacity() {
    let mut terminal = session();
    terminal.write_vt(b"\x1b[?25l\x1b[38;2;210;170;130;48;2;30;60;90;2;4;9m ");
    let (frame, _) = checkpoint(&mut terminal, "faint-decorations");
    for y in 0..CELL_HEIGHT {
        for x in 0..CELL_WIDTH {
            let expected = if y == 12 || y == 21 {
                [120, 115, 110, 255]
            } else {
                [30, 60, 90, 255]
            };
            assert_eq!(pixel(&frame, PADDING + x, PADDING + y), expected);
        }
    }
}

#[test]
fn faint_reset_22_and_invisible_text_preserve_pixels() {
    let mut terminal = session();
    let mut render = |sgr: &str| {
        terminal.write_vt(format!("\x1b[?25l\x1b[0m\x1b[2J\x1b[H\x1b[{sgr}mMMMM").as_bytes());
        terminal.capture_frame().unwrap()
    };
    let plain = render("0");
    assert!(plain.pixels == render("2;22").pixels);
    assert!(plain.pixels == render("1;2;22").pixels);
    assert!(render("8").pixels == render("2;8").pixels);
}

/// Pixel assertions cover glyphs, spaces, wide continuations, sprites, and SGR reset together.
#[test]
fn text_decorations_cover_cells_and_reset() {
    let mut terminal = session();
    let mut render = |sgr: &str, name: &str| {
        let vt =
            format!("\x1b[?25l\x1b[0m\x1b[2J\x1b[H\x1b[38;2;210;170;130m\x1b[{sgr}mM 界─\x1b[0mX");
        terminal.write_vt(vt.as_bytes());
        checkpoint(&mut terminal, name).0
    };
    let plain = render("24;29", "decorations-plain");
    for (sgr, name, lines) in [
        ("4", "decorations-underline", vec![21]),
        ("9", "decorations-strike", vec![12]),
        ("4;9", "decorations-both", vec![12, 21]),
    ] {
        let decorated = render(sgr, name);
        assert_ne!(plain.pixels, decorated.pixels, "{name} must be visible");
        for y in 0..decorated.height {
            for x in 0..decorated.width {
                let actual = pixel(&decorated, x, y);
                if (PADDING..PADDING + 5 * CELL_WIDTH).contains(&x)
                    && lines.iter().any(|line| y == PADDING + line)
                {
                    assert_eq!(actual, [210, 170, 130, 255], "{name} at ({x}, {y})");
                } else {
                    assert_eq!(actual, pixel(&plain, x, y), "{name} at ({x}, {y})");
                }
            }
        }
    }
    let hidden = render("8", "decorations-hidden");
    let hidden_decorations = render("8;4;9", "decorations-hidden-styled");
    assert_eq!(hidden.pixels, hidden_decorations.pixels);
}

/// Each underline style has its own shape, repeats in every cell, and takes the SGR 58 color.
#[test]
fn underline_styles_and_overline_draw_distinct_lines() {
    const TEXT: [u8; 4] = [210, 170, 130, 255];
    const LINE: [u8; 4] = [40, 200, 90, 255];
    let mut terminal = session();
    let mut render = |sgr: &str, name: &str| {
        let vt = format!(
            "\x1b[?25l\x1b[0m\x1b[2J\x1b[H\x1b[38;2;210;170;130;58:2::40:200:90;{sgr}m    \x1b[0m "
        );
        terminal.write_vt(vt.as_bytes());
        checkpoint(&mut terminal, name).0
    };
    // For each style: the color, the fully covered rows, and the inked columns in one of them.
    let all: Vec<u32> = (0..CELL_WIDTH).collect();
    for (sgr, name, color, rows, columns) in [
        ("4", "decorations-single", LINE, vec![21], all.clone()),
        ("4:2", "decorations-double", LINE, vec![20, 22], all.clone()),
        (
            "4:5",
            "decorations-dashed",
            LINE,
            vec![21],
            vec![0, 1, 2, 3, 4, 10, 11],
        ),
        ("53", "decorations-overline", TEXT, vec![0], all),
    ] {
        // A cell's last dash runs into the next cell, where it joins that cell's first dash.
        let overhang = if sgr == "4:5" { 3 } else { 0 };
        let frame = render(sgr, name);
        for y in 0..frame.height {
            for x in 0..frame.width {
                let inside = (PADDING..PADDING + 4 * CELL_WIDTH + overhang).contains(&x)
                    && columns.contains(&((x - PADDING) % CELL_WIDTH))
                    && rows.iter().any(|row| y == PADDING + row);
                let expected = if inside { color } else { BACKGROUND };
                assert_eq!(pixel(&frame, x, y), expected, "{name} at ({x}, {y})");
            }
        }
    }
    // Curves are antialiased, so check their shape instead of exact pixels.
    let ink = |frame: &Frame, x: u32| -> Vec<u32> {
        (0..2 * CELL_HEIGHT)
            .filter(|y| pixel(frame, PADDING + x, PADDING + y) != BACKGROUND)
            .collect()
    };
    let curly = render("4:3", "decorations-curly");
    let (edge, crest) = (ink(&curly, CELL_WIDTH), ink(&curly, CELL_WIDTH * 3 / 2));
    assert!(
        crest.iter().max() < edge.iter().min(),
        "a curl rises from the cell edge to its middle: {edge:?} {crest:?}"
    );
    let dotted = render("4:4", "decorations-dotted");
    let green = |x: u32| pixel(&dotted, PADDING + x, PADDING + 21)[1];
    let dots = (CELL_WIDTH..2 * CELL_WIDTH)
        .filter(|x| green(*x) > green(x - 1) && green(*x) > green(x + 1));
    assert_eq!(dots.count(), 4, "each cell has four separate dots");
    for frame in [&curly, &dotted] {
        assert_eq!(cell(frame, 1, 0), cell(frame, 2, 0));
        // A curl's rounded end reaches slightly into the next cell, but no further.
        assert_solid(&cell(frame, 5, 0), BACKGROUND);
    }
}

#[test]
fn underline_color_uses_the_palette_and_ignores_inverse() {
    let theme = TerminalTheme::default();
    let red = theme.palette[1];
    let mut terminal = session_with_theme(theme);
    terminal.write_vt(b"\x1b[?25l\x1b[38;2;210;170;130;48;2;30;60;90;4;58:5:1m \x1b[7m \x1b[59m ");
    let (frame, _) = checkpoint(&mut terminal, "decorations-color");
    let line = |column: u32| pixel(&frame, PADDING + column * CELL_WIDTH, PADDING + 21);
    assert_eq!(line(0), [red.r, red.g, red.b, 255]);
    assert_eq!(line(1), [red.r, red.g, red.b, 255]);
    assert_eq!(line(2), [30, 60, 90, 255], "SGR 59 restores the text color");
}

/// A full block hides the underline and overline below it, but not the strikethrough above it.
#[test]
fn underline_and_overline_are_below_text() {
    let mut terminal = session();
    terminal.write_vt("\x1b[?25l\x1b[38;2;210;170;130;58:2::40:200:90;4:2;53m█".as_bytes());
    let (frame, _) = checkpoint(&mut terminal, "decorations-below-text");
    assert_solid(&cell(&frame, 0, 0), [210, 170, 130, 255]);
}

/// A curl hangs into the next row, so redrawing only that row must keep it.
#[test]
fn curly_underline_survives_a_change_to_the_next_row() {
    let mut terminal = session();
    terminal.write_vt(b"\x1b[?25l\x1b[4:3mcurly\x1b[0m");
    let (before, _) = checkpoint(&mut terminal, "decorations-curly-alone");
    terminal.write_vt(b"\x1b[2;1Hnext\x1b[2;1H\x1b[2K");
    terminal.capture_frame().unwrap();
    let (after, _) = checkpoint(&mut terminal, "decorations-curly-redrawn");
    assert!(cell(&before, 0, 1).iter().any(|pixel| *pixel != BACKGROUND));
    assert!(before.pixels == after.pixels);
}

#[test]
fn decorations_fit_a_one_pixel_cell() {
    let text = TextSettings {
        font_size: 42.0,
        line_height: 0.01,
        padding: 0,
        ..TextSettings::default()
    };
    let mut terminal = GhosttyFrameCapture
        .open(CaptureRequest {
            canvas: PixelSize::new(text.cell_width(), 1),
            grid: TerminalGrid::new(1, 1),
            text,
            theme: TerminalTheme::default(),
        })
        .unwrap();
    for underline in 1..=5 {
        terminal.write_vt(format!("\x1b[H\x1b[4:{underline};53m ").as_bytes());
        terminal.capture_frame().unwrap();
    }
}

#[test]
fn text_decorations_follow_inverse_foreground() {
    let mut terminal = session();
    terminal.write_vt(b"\x1b[?25l\x1b[38;2;210;170;130;48;2;30;60;90;7;4;9m ");
    let (frame, _) = checkpoint(&mut terminal, "decorations-inverse");
    for x in PADDING..PADDING + CELL_WIDTH {
        assert_eq!(pixel(&frame, x, PADDING + 12), [30, 60, 90, 255]);
        assert_eq!(pixel(&frame, x, PADDING + 21), [30, 60, 90, 255]);
    }
}

#[test]
fn text_decoration_thickness_scales_and_clips_to_small_cells() {
    for (font_size, line_height, height, underline, strike, thickness) in
        [(42.0, 1.0, 42, 37, 21, 3), (42.0, 0.01, 1, 0, 0, 1)]
    {
        let text = TextSettings {
            font_size,
            line_height,
            padding: 0,
            ..TextSettings::default()
        };
        let width = text.cell_width();
        let mut terminal = GhosttyFrameCapture
            .open(CaptureRequest {
                canvas: PixelSize::new(width, height + 2),
                grid: TerminalGrid::new(1, 1),
                text,
                theme: TerminalTheme::default(),
            })
            .unwrap();
        terminal.write_vt(b"\x1b[?25l\x1b[38;2;210;170;130;4;9m ");
        let frame = terminal.capture_frame().unwrap();
        for y in 0..height + 2 {
            for x in 0..width {
                let is_line = (underline..underline + thickness).contains(&y)
                    || (strike..strike + thickness).contains(&y);
                assert_eq!(pixel(&frame, x, y) == [210, 170, 130, 255], is_line);
            }
        }
    }
}

#[test]
fn cell_graphics_demo_image() {
    let mut terminal = GhosttyFrameCapture
        .open(CaptureRequest {
            canvas: PixelSize::new(780, 350),
            grid: TerminalGrid::new(53, 11),
            text: TextSettings {
                font_family: None,
                font_size: 20.0,
                letter_spacing: 1.0,
                line_height: 1.2,
                padding: 40,
                ligatures: false,
            },
            theme: TerminalTheme::from_name("Catppuccin Mocha").unwrap(),
        })
        .unwrap();
    terminal.write_vt(include_bytes!("fixtures/cell-graphics.vt"));
    let (frame, state) = checkpoint_with_size(&mut terminal, "cell-graphics-demo", (780, 350));
    assert!(state.viewport_text.contains("Betamax · Terminal previews"));
    assert!(!state.cursor.visible);
    // The demo uses 13×24 cells. Check the complete fill and uninterrupted border spans.
    let green = [166, 227, 161, 255];
    let foreground = [205, 214, 244, 255];
    for y in 40 + 4 * 24..40 + 5 * 24 {
        for x in 40 + 13..40 + 45 * 13 {
            assert_eq!(pixel(&frame, x, y), green);
        }
    }
    for x in 40 + 6..=40 + 45 * 13 + 6 {
        assert_eq!(pixel(&frame, x, 40 + 5 * 24 + 12), foreground);
    }
    for y in 40 + 3 * 24 + 12..=40 + 5 * 24 + 12 {
        assert_eq!(pixel(&frame, 40 + 6, y), foreground);
        assert_eq!(pixel(&frame, 40 + 45 * 13 + 6, y), foreground);
    }

    terminal.write_vt(b"\x1b[5;24H\x1b[32m                      ");
    let half = terminal.capture_frame().unwrap();
    assert_demo_gif(&frame, &half);
}

/// Exercise the public GIF writer and inspect decoded animation pixels, not just file creation.
fn assert_demo_gif(full: &Frame, half: &Frame) {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temporary =
        std::env::temp_dir().join(format!("betamax-demo-{}-{suffix}.gif", std::process::id()));
    let path = std::env::var_os("BETAMAX_FIDELITY_OUTPUT")
        .map(|directory| PathBuf::from(directory).join("cell-graphics-demo.gif"))
        .unwrap_or_else(|| temporary.clone());
    let frames = [
        (full.clone(), Duration::from_millis(100)),
        (half.clone(), Duration::from_millis(250)),
    ];
    write_gif(&path, &frames).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    if path == temporary {
        std::fs::remove_file(&path).unwrap();
    }
    // Composite frames: later GIF frames only store the pixels that changed.
    let decoded = GifDecoder::new(Cursor::new(bytes))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    assert_eq!(decoded.len(), 2);
    for ((expected, delay), decoded) in [(full, 100), (half, 250)].into_iter().zip(decoded) {
        assert_eq!(decoded.delay().numer_denom_ms(), (delay, 1));
        let decoded = decoded.into_buffer();
        assert_eq!(decoded.dimensions(), (780, 350));
        // GIF palette quantization may shift colors slightly; every fill/border pixel must remain.
        for y in 40 + 4 * 24..=40 + 5 * 24 + 12 {
            for x in 40 + 6..=40 + 45 * 13 + 6 {
                let offset = ((y * 780 + x) * 4) as usize;
                let actual = &decoded.as_raw()[offset..offset + 4];
                let expected = pixel(expected, x, y);
                assert!(
                    actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3),
                    "GIF pixel ({x}, {y}) differs: {actual:?} vs {expected:?}"
                );
            }
        }
    }
}

#[test]
fn blocks_and_borders_have_no_cell_seams() {
    let mut terminal = session();
    terminal.write_vt("\x1b[?25l\x1b[38;2;240;220;180m┌──┐\r\n│██│\r\n└──┘".as_bytes());
    let (frame, _) = checkpoint(&mut terminal, "cell-graphics");
    let ink = [240, 220, 180, 255];
    assert_solid(&cell(&frame, 1, 1), ink);
    assert_solid(&cell(&frame, 2, 1), ink);
    for x in PADDING + CELL_WIDTH / 2..=PADDING + 3 * CELL_WIDTH + CELL_WIDTH / 2 {
        assert_eq!(pixel(&frame, x, PADDING + CELL_HEIGHT / 2), ink);
        assert_eq!(
            pixel(&frame, x, PADDING + 2 * CELL_HEIGHT + CELL_HEIGHT / 2),
            ink
        );
    }
    for y in PADDING + CELL_HEIGHT / 2..=PADDING + 2 * CELL_HEIGHT + CELL_HEIGHT / 2 {
        assert_eq!(pixel(&frame, PADDING + CELL_WIDTH / 2, y), ink);
        assert_eq!(
            pixel(&frame, PADDING + 3 * CELL_WIDTH + CELL_WIDTH / 2, y),
            ink
        );
    }
}

#[test]
fn full_screen_layout_and_selection() {
    let mut terminal = session();
    terminal.write_vt(LAYOUT.as_bytes());
    let (frame, state) = checkpoint(&mut terminal, "layout");
    assert_eq!(state.size, [32, 10]);
    assert_eq!(state.scrollback_rows, 0);
    assert!(!state.cursor.visible);
    assert_eq!(
        state.viewport_text,
        concat!(
            "┌──────────────────────────────┐\n",
            "│ Files | Preview              │\n",
            "├──────────────────────────────┤\n",
            "│ src/                         │\n",
            "│ > main.rs                    │\n",
            "│ Cargo.toml                   │\n",
            "│                              │\n",
            "│ 2 files                      │\n",
            "├──────────────────────────────┤\n",
            "└─ q:quit ─────────────────────┘\n",
        )
    );
    let selected_style = state.viewport[4].iter().find_map(|span| match span {
        StateSpan::Styled(text, index) if text.contains("> main.rs") => Some(&state.styles[*index]),
        _ => None,
    });
    let selected_style = selected_style.expect("selected row has a style");
    assert_eq!(selected_style.fg.as_deref(), Some("#f0dcb4"));
    assert_eq!(selected_style.bg.as_deref(), Some("#284664"));

    assert_solid(&cell(&frame, 20, 4), SELECTION);
    assert_solid(&cell(&frame, 20, 5), BACKGROUND);
    for (x, y) in [(0, 0), (31, 0), (0, 9), (31, 9), (2, 1), (4, 4)] {
        assert_ink(
            &cell(&frame, x, y),
            if y == 4 { SELECTION } else { BACKGROUND },
        );
    }
    assert_eq!(pixel(&frame, 0, 0), BACKGROUND, "padding remains untouched");

    // A partial redraw must erase old glyphs and selection backgrounds, including blank cells.
    terminal.write_vt(b"\x1b[5;2H\x1b[0m                              ");
    let (redrawn, _) = checkpoint(&mut terminal, "layout-cleared");
    for x in 1..31 {
        assert_solid(&cell(&redrawn, x, 4), BACKGROUND);
    }
    assert_eq!(cell(&frame, 0, 4), cell(&redrawn, 0, 4));
    assert_eq!(cell(&frame, 31, 4), cell(&redrawn, 31, 4));
}

#[test]
fn wide_characters_and_combining_marks_preserve_columns() {
    let mut terminal = session();
    terminal.write_vt(UNICODE.as_bytes());
    let (frame, state) = checkpoint(&mut terminal, "unicode");
    // Current state JSON represents a wide character's continuation cell as a space.
    assert_eq!(state.viewport_text, "界 X\ne\u{301}X\néX\neX\n  X\n");
    assert_eq!((state.cursor.x, state.cursor.y), (3, 4));
    assert_eq!(
        cell(&frame, 2, 0),
        cell(&frame, 2, 4),
        "wide glyph advances two cells"
    );
    assert_eq!(
        cell(&frame, 1, 1),
        cell(&frame, 1, 3),
        "combining mark consumes no cell"
    );
    assert_ink(&cell(&frame, 1, 1), BACKGROUND);
    assert_eq!(
        cell(&frame, 0, 1),
        cell(&frame, 0, 2),
        "canonical accents render alike"
    );
    assert_ne!(
        cell(&frame, 0, 1),
        cell(&frame, 0, 3),
        "accent must be visible"
    );

    // Split UTF-8 and CSI sequences at every byte boundary, as a PTY is allowed to do.
    let mut fragmented = session();
    for byte in UNICODE.as_bytes() {
        fragmented.write_vt(&[*byte]);
    }
    let (fragmented_frame, fragmented_state) = checkpoint(&mut fragmented, "unicode-fragmented");
    assert_eq!(frame.pixels, fragmented_frame.pixels);
    assert_eq!(json(&state), json(&fragmented_state));
}

#[test]
fn wide_glyph_retains_ink_in_both_cells() {
    let mut terminal = session();
    terminal.write_vt("\x1b[?25l界X".as_bytes());
    let (frame, state) = checkpoint(&mut terminal, "wide-glyph");
    assert_eq!(state.viewport_text, "界 X\n");
    assert_eq!(state.cursor.x, 3);
    assert_ink(&cell(&frame, 0, 0), BACKGROUND);
    assert_ink(&cell(&frame, 1, 0), BACKGROUND);
}

/// Only macOS always has a color emoji font installed.
#[cfg(target_os = "macos")]
#[test]
fn emoji_presentation_is_colored_and_stays_clear_of_the_next_cell() {
    let is_red = |pixels: &[[u8; 4]]| {
        pixels
            .iter()
            .any(|[r, g, b, _]| *r > 180 && *g < 90 && *b < 90)
    };
    let capture = |text: &str| {
        let mut terminal = session();
        terminal.write_vt(format!("\x1b[?25l{text}").as_bytes());
        checkpoint(&mut terminal, "emoji").0
    };
    let crowded = capture("\u{2764}\u{fe0f}X");
    assert!(is_red(&cell(&crowded, 0, 0)));
    assert_eq!(cell(&crowded, 1, 0), cell(&capture(" X"), 1, 0));
    assert!(
        is_red(&cell(&capture("\u{2764}\u{fe0f} "), 1, 0)),
        "uses the blank cell"
    );
    assert!(!is_red(&cell(&capture("\u{2764}X"), 0, 0)));
}

#[test]
fn wide_glyph_preserves_adjacent_styles_and_cursor() {
    let mut terminal = session();
    terminal.write_vt(
        concat!(
            "\x1b[?25l\x1b[48;2;40;70;100m界",
            "\x1b[48;2;100;30;50mX ",
            "\x1b[2;1H\x1b[48;2;40;70;100m界",
            "\x1b[48;2;100;30;50m  ",
            "\x1b[3;3HX ",
        )
        .as_bytes(),
    );
    let (hidden, _) = checkpoint(&mut terminal, "wide-styled");
    for x in 0..2 {
        assert_ink(&cell(&hidden, x, 0), SELECTION);
        assert_eq!(cell(&hidden, x, 0), cell(&hidden, x, 1));
        assert_eq!(pixel(&hidden, PADDING + x * CELL_WIDTH, PADDING), SELECTION);
    }
    assert_eq!(cell(&hidden, 2, 0), cell(&hidden, 2, 2));
    assert_solid(&cell(&hidden, 3, 0), [100, 30, 50, 255]);
    assert_solid(&cell(&hidden, 2, 1), [100, 30, 50, 255]);

    // On either half of a wide glyph, the cursor covers both, and the glyph's ink stays visible.
    terminal.write_vt(b"\x1b[1;2H\x1b[?25h\x1b[2 q");
    let (cursor, _) = checkpoint(&mut terminal, "wide-cursor");
    for x in 0..2 {
        assert_eq!(pixel(&cursor, PADDING + x * CELL_WIDTH, PADDING), CURSOR);
        assert_ink(&cell(&cursor, x, 0), CURSOR);
    }
    assert_eq!(cell(&cursor, 2, 0), cell(&hidden, 2, 0));
    terminal.write_vt(b"\x1b[1;1H");
    assert!(terminal.capture_frame().unwrap().pixels == cursor.pixels);
    assert_eq!(
        terminal.capture_frame_with_cursor(false).unwrap().pixels,
        hidden.pixels
    );
}

#[test]
fn wide_glyph_erasure_and_replacement_leave_no_ink() {
    // Exercise edits at both halves, and compare the entire frame to a fresh terminal.
    for (name, edit, expected) in [
        ("replace", "\x1b[1;1HA", "A X"),
        ("erase", "\x1b[1;1H\x1b[2X", "  X"),
        ("erase-continuation", "\x1b[1;2H\x1b[X", "  X"),
        ("replace-continuation", "\x1b[1;2HA", " AX"),
    ] {
        let mut terminal = session();
        terminal.write_vt("\x1b[?25l\x1b[48;2;40;70;100m界X".as_bytes());
        let (before, _) = checkpoint(&mut terminal, &format!("wide-{name}-before"));
        assert_ink(&cell(&before, 1, 0), SELECTION);
        terminal.write_vt(edit.as_bytes());
        let (after, _) = checkpoint(&mut terminal, &format!("wide-{name}"));
        let mut reference = session();
        reference.write_vt(format!("\x1b[?25l\x1b[48;2;40;70;100m{expected}").as_bytes());
        assert_eq!(
            after.pixels,
            reference.capture_frame().unwrap().pixels,
            "{name}"
        );
        assert_eq!(cell(&before, 2, 0), cell(&after, 2, 0));
    }
}

#[test]
fn alternate_screen_restores_primary_pixels_cursor_and_scrollback() {
    let mut terminal = session();
    terminal.write_vt(b"\x1b[?25l");
    for index in 0..14 {
        terminal.write_vt(format!("line {index:02}\r\n").as_bytes());
    }
    terminal.write_vt(b"\x1b[4;6H");
    let (primary, primary_state) = checkpoint(&mut terminal, "primary");
    assert_eq!(primary_state.scrollback_rows, 5);
    assert_eq!(
        primary_state.scrollback_text,
        "line 00\nline 01\nline 02\nline 03\nline 04\n"
    );
    assert_eq!(
        primary_state.viewport_text,
        "line 05\nline 06\nline 07\nline 08\nline 09\nline 10\nline 11\nline 12\nline 13\n"
    );
    assert_eq!((primary_state.cursor.x, primary_state.cursor.y), (5, 3));

    terminal.write_vt(LAYOUT.as_bytes());
    let (alternate, alternate_state) = checkpoint(&mut terminal, "alternate");
    assert_eq!(alternate_state.scrollback_rows, 0);
    assert!(alternate_state.scrollback_text.is_empty());
    assert!(!alternate_state.viewport_text.contains("line"));
    assert_ne!(alternate.pixels, primary.pixels);

    terminal.write_vt(b"\x1b[?1049l");
    let (restored, restored_state) = checkpoint(&mut terminal, "restored");
    assert_eq!(
        restored.pixels, primary.pixels,
        "alternate screen must not leak pixels"
    );
    assert_eq!(json(&restored_state), json(&primary_state));
    assert_eq!(
        terminal.capture_frame().unwrap().pixels,
        restored.pixels,
        "reading scrollback must restore the viewport"
    );
}

#[test]
fn viewport_scroll_moves_through_scrollback_and_holds_across_output() {
    let mut terminal = session();
    terminal.write_vt(b"\x1b[?25l");
    for index in 0..14 {
        terminal.write_vt(format!("line {index:02}\r\n").as_bytes());
    }
    let bottom = terminal.capture_frame().unwrap();

    terminal.scroll_viewport(-3).unwrap();
    let state = terminal.terminal_state().unwrap();
    assert_eq!(
        state.viewport_text,
        "line 02\nline 03\nline 04\nline 05\nline 06\nline 07\nline 08\nline 09\nline 10\nline 11\n"
    );
    assert_eq!(
        state.scrollback_rows, 5,
        "scrolling does not change history"
    );
    assert_eq!(
        top_row(&mut terminal),
        "line 02",
        "state reads must keep the scrolled viewport"
    );
    assert_ne!(terminal.capture_frame().unwrap().pixels, bottom.pixels);

    // Like Ghostty and xterm.js, new output does not pull a scrolled viewport down.
    terminal.write_vt(b"line 14\r\n");
    assert_eq!(top_row(&mut terminal), "line 02");

    // Both ends clamp.
    terminal.scroll_viewport(-100).unwrap();
    assert_eq!(top_row(&mut terminal), "line 00");
    terminal.scroll_viewport(100).unwrap();
    assert_eq!(top_row(&mut terminal), "line 06");

    terminal.scroll_viewport(-2).unwrap();
    terminal.scroll_viewport_to_bottom();
    assert_eq!(top_row(&mut terminal), "line 06");
}

fn top_row(terminal: &mut GhosttySession) -> String {
    let text = terminal.screen_text().unwrap();
    text.lines()
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_owned()
}

#[test]
fn viewport_scroll_is_a_no_op_on_the_alternate_screen() {
    let mut terminal = session();
    for index in 0..14 {
        terminal.write_vt(format!("line {index:02}\r\n").as_bytes());
    }
    terminal.write_vt(LAYOUT.as_bytes());
    let alternate = terminal.capture_frame().unwrap();
    terminal.scroll_viewport(-3).unwrap();
    assert_eq!(terminal.capture_frame().unwrap().pixels, alternate.pixels);
}

#[test]
fn inverse_colors_and_cursor_visibility() {
    let mut terminal = session();
    terminal.write_vt(
        concat!(
            "\x1b[?25l\x1b[38;2;240;220;180;48;2;40;70;100;7mX ",
            "\x1b[2;1H\x1b[0;38;2;40;70;100;48;2;240;220;180mX ",
            "\x1b[0m\x1b[4;4H",
        )
        .as_bytes(),
    );
    let (hidden, state) = checkpoint(&mut terminal, "inverse-hidden");
    assert!(!state.cursor.visible);
    assert_eq!(cell(&hidden, 0, 0), cell(&hidden, 0, 1));
    assert_solid(&cell(&hidden, 1, 0), [240, 220, 180, 255]);
    assert_ink(&cell(&hidden, 0, 0), [240, 220, 180, 255]);
    terminal.write_vt(b"\x1b[?25h\x1b[2 q");
    let (visible, state) = checkpoint(&mut terminal, "cursor-block");
    assert!(state.cursor.visible);
    assert_eq!((state.cursor.x, state.cursor.y), (3, 3));
    assert_solid(&cell(&visible, 3, 3), [0, 122, 204, 255]);
    assert_eq!(
        terminal.capture_frame_with_cursor(false).unwrap().pixels,
        hidden.pixels
    );
    // Cursor changes are confined to the requested cell.
    for y in 0..u32::from(ROWS) {
        for x in 0..u32::from(COLUMNS) {
            if (x, y) != (3, 3) {
                assert_eq!(cell(&visible, x, y), cell(&hidden, x, y));
            }
        }
    }
}

/// The cell under a block cursor looks like the same text drawn in the theme's cursor text color
/// on the cursor's color, whatever style, colors, or shape the text has.
#[test]
fn block_cursor_shows_the_text_under_it() {
    for (name, sgr, text, control_sgr, column) in [
        ("plain", "", "M", "", 1),
        ("bold-italic", "1;3", "M", "1;3", 1),
        ("faint", "2", "M", "", 1),
        ("colored", "31;42", "M", "", 1),
        ("inverse", "7", "M", "", 1),
        ("curly", "4:3;58:2::40:200:90", "g", "4:3", 1),
        ("lines", "4:2;53;9", "g", "4:2;53;9", 1),
        ("lines-on-space", "4", " ", "4", 1),
        ("sprite", "", "─", "", 1),
        ("combining", "", "e\u{301}", "", 1),
        ("wide", "", "界", "", 1),
        ("wide-tail", "4", "界", "4", 2),
        ("emoji", "", "🙂", "", 1),
        ("emoji-tail", "", "🙂", "", 2),
    ] {
        for (color, osc, background) in [
            ("theme", "", "0;122;204"),
            ("program", "\x1b]12;#e0b040\x1b\\", "224;176;64"),
        ] {
            let mut terminal = session();
            // The blank columns on both sides keep neighboring ink out of the compared cell.
            let position = column + 1;
            terminal.write_vt(
                format!("{osc}\x1b[1;2H\x1b[{sgr}m{text}\x1b[0m\x1b[1;{position}H\x1b[2 q")
                    .as_bytes(),
            );
            let (actual, _) = checkpoint(&mut terminal, &format!("cursor-{name}-{color}"));
            let mut reference = session();
            reference.write_vt(
                format!(
                    "\x1b[?25l\x1b[1;2H\x1b[38;2;191;219;254;48;2;{background};{control_sgr}m{text}"
                )
                .replace(";m", "m")
                .as_bytes(),
            );
            let expected = reference.capture_frame().unwrap();
            let covered = if "界🙂".contains(text) {
                1..3
            } else {
                column..column + 1
            };
            for column in covered.clone() {
                assert!(
                    cell(&actual, column, 0) == cell(&expected, column, 0),
                    "{name} with the {color} cursor color, column {column}"
                );
            }
            let hidden = terminal.capture_frame_with_cursor(false).unwrap();
            for other in (0..5).filter(|other| !covered.contains(other)) {
                assert!(
                    cell(&actual, other, 0) == cell(&hidden, other, 0),
                    "{name} changed column {other}"
                );
            }
        }
    }
}

/// Saves the gallery checkpoint; `tests/ligatures.rs` checks which cells join and how they fit.
#[cfg(feature = "bundled-font")]
#[test]
fn ligatures_leave_terminal_state_alone() {
    let states = [false, true].map(|ligatures| {
        let text = TextSettings {
            font_size: 20.0,
            letter_spacing: 0.8,
            line_height: 1.2,
            padding: PADDING,
            ligatures,
            ..TextSettings::default()
        };
        let mut terminal = GhosttyFrameCapture
            .open(CaptureRequest {
                canvas: PixelSize::new(392, 248),
                grid: TerminalGrid::new(COLUMNS, ROWS),
                text,
                theme: TerminalTheme::default(),
            })
            .unwrap();
        terminal.write_vt(
            b"-> => ==> != === !== <= >=\r\n<!-- --> |> ~~> 0xFF www ***\r\n\x1b[31m=\x1b[32m=>\x1b[0m \x1b[44m=\x1b[45m=>\x1b[0m \x1b[1m==>\x1b[0m \x1b[3m==>\x1b[0m \x1b[4m==>\x1b[0m\r\ncursor ==>\x1b[2D",
        );
        let name = if ligatures { "ligatures-on" } else { "ligatures-off" };
        json(&checkpoint(&mut terminal, name).1)
    });
    assert_eq!(states[0], states[1]);
}

#[test]
fn block_cursor_hides_invisible_text() {
    let mut terminal = session();
    terminal.write_vt(b"\x1b[8;4mM\x1b[H\x1b[2 q");
    assert_solid(&cell(&terminal.capture_frame().unwrap(), 0, 0), CURSOR);
}

/// Without a color from the theme, the text takes the background, even one a program sets.
#[test]
fn block_cursor_text_defaults_to_the_background() {
    let theme = r##"{"background":"#102040","cursor":"#ffffff"}"##;
    let mut terminal = session_with_theme(TerminalTheme::from_name(theme).unwrap());
    let middle = (PADDING + CELL_WIDTH / 2, PADDING + CELL_HEIGHT / 2);
    terminal.write_vt("█\x1b[H\x1b[2 q".as_bytes());
    let frame = terminal.capture_frame().unwrap();
    assert_eq!(pixel(&frame, middle.0, middle.1), BACKGROUND);
    terminal.write_vt(b"\x1b]11;#302010\x1b\\");
    let frame = terminal.capture_frame().unwrap();
    assert_eq!(pixel(&frame, middle.0, middle.1), [48, 32, 16, 255]);
}

/// An underline cursor spans a wide character; a bar stays thin at its left edge.
#[test]
fn bar_and_underline_cursors_fit_wide_characters() {
    for (style, covered) in [
        (6, (0..2, 0..CELL_HEIGHT)),
        (4, (0..2 * CELL_WIDTH, 21..24)),
    ] {
        for column in [1, 2] {
            let mut terminal = session();
            terminal.write_vt(format!("界X\x1b[1;{column}H\x1b[{style} q").as_bytes());
            let shown = terminal.capture_frame_with_cursor(true).unwrap();
            let hidden = terminal.capture_frame_with_cursor(false).unwrap();
            for y in 0..CELL_HEIGHT {
                for x in 0..3 * CELL_WIDTH {
                    let expected = if covered.0.contains(&x) && covered.1.contains(&y) {
                        CURSOR
                    } else {
                        pixel(&hidden, PADDING + x, PADDING + y)
                    };
                    assert_eq!(pixel(&shown, PADDING + x, PADDING + y), expected);
                }
            }
        }
    }
}

/// Bar and underline cursors cover part of the cell and leave the rest of the text alone.
#[test]
fn bar_and_underline_cursors_do_not_recolor_text() {
    for (style, covered) in [(6, (0..2, 0..CELL_HEIGHT)), (4, (0..CELL_WIDTH, 21..24))] {
        let mut terminal = session();
        terminal.write_vt(format!("\x1b[4mMg\x1b[H\x1b[{style} q").as_bytes());
        let shown = terminal.capture_frame_with_cursor(true).unwrap();
        let hidden = terminal.capture_frame_with_cursor(false).unwrap();
        for y in 0..CELL_HEIGHT {
            for x in 0..CELL_WIDTH {
                let expected = if covered.0.contains(&x) && covered.1.contains(&y) {
                    CURSOR
                } else {
                    pixel(&hidden, PADDING + x, PADDING + y)
                };
                assert_eq!(pixel(&shown, PADDING + x, PADDING + y), expected);
            }
        }
    }
}

fn session() -> GhosttySession {
    session_with_theme(TerminalTheme::default())
}

fn session_with_theme(theme: TerminalTheme) -> GhosttySession {
    // Do not silently pass image tests with missing fonts / an entirely blank raster.
    static FONT: OnceLock<String> = OnceLock::new();
    let family = FONT.get_or_init(|| {
        let family = if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(windows) {
            "Consolas"
        } else {
            "DejaVu Sans Mono"
        };
        let mut fonts = cosmic_text::FontSystem::new();
        assert!(
            fonts
                .db()
                .faces()
                .any(|face| face.families.iter().any(|(name, _)| name == family)),
            "renderer fidelity tests require {family}; see docs/renderer-fidelity.md"
        );
        assert_cjk_fallback(&mut fonts, family);
        family.to_owned()
    });
    let text = TextSettings {
        font_family: Some(family.clone()),
        font_size: 20.0,
        letter_spacing: 0.8,
        line_height: 1.2,
        padding: PADDING,
        ligatures: false,
    };
    assert_eq!(
        (text.cell_width(), text.cell_height()),
        (CELL_WIDTH, CELL_HEIGHT)
    );
    GhosttyFrameCapture
        .open(CaptureRequest {
            canvas: PixelSize::new(392, 248),
            grid: TerminalGrid::new(COLUMNS, ROWS),
            text,
            theme,
        })
        .unwrap()
}

// Inspect the actual fallback chosen by the same shaper/settings as the renderer. Merely
// finding an installed CJK family or visible pixels would also allow a .notdef box to pass.
fn assert_cjk_fallback(fonts: &mut cosmic_text::FontSystem, family: &str) {
    use cosmic_text::{Attrs, Buffer, Family, Metrics, Shaping};

    let mut buffer = Buffer::new(fonts, Metrics::new(20.0, CELL_HEIGHT as f32));
    buffer.set_size(Some(CELL_WIDTH as f32 * 2.0), Some(CELL_HEIGHT as f32));
    let attrs = Attrs::new()
        .family(Family::Name(family))
        .letter_spacing(0.8 / 20.0);
    buffer.set_text("界", &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(fonts, false);
    let glyphs: Vec<_> = buffer.layout_runs().flat_map(|run| run.glyphs).collect();
    assert_eq!(glyphs.len(), 1, "expected one shaped CJK glyph");
    let glyph = glyphs[0];
    assert_ne!(glyph.glyph_id, 0,
        "missing CJK fallback for 界; install fonts-noto-cjk on Linux; see docs/renderer-fidelity.md");
    let font = fonts.get_font(glyph.font_id, glyph.font_weight).unwrap();
    assert_ne!(
        font.as_swash().charmap().map('界'),
        0,
        "selected font must cover 界"
    );
    let face = fonts.db().face(glyph.font_id).unwrap();
    eprintln!(
        "CJK fallback: {:?}, glyph {}",
        face.families, glyph.glyph_id
    );
}

fn checkpoint(terminal: &mut GhosttySession, name: &str) -> (Frame, TerminalState) {
    checkpoint_with_size(terminal, name, (392, 248))
}

fn checkpoint_with_size(
    terminal: &mut GhosttySession,
    name: &str,
    size: (u32, u32),
) -> (Frame, TerminalState) {
    let frame = terminal.capture_frame().unwrap();
    let state = terminal.terminal_state().unwrap();
    // Opt-in artifacts are written before assertions so failures can be inspected too.
    if let Some(directory) = std::env::var_os("BETAMAX_FIDELITY_OUTPUT") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        write_png(&directory.join(format!("{name}.png")), &frame).unwrap();
        std::fs::write(
            directory.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&state).unwrap(),
        )
        .unwrap();
    }
    assert_eq!((frame.width, frame.height), size);
    assert!(frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 255));
    (frame, state)
}

fn json(state: &TerminalState) -> serde_json::Value {
    serde_json::to_value(state).unwrap()
}

fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let offset = y as usize * frame.stride + x as usize * 4;
    frame.pixels[offset..offset + 4].try_into().unwrap()
}

fn cell(frame: &Frame, column: u32, row: u32) -> Vec<[u8; 4]> {
    let x = PADDING + column * CELL_WIDTH;
    let y = PADDING + row * CELL_HEIGHT;
    (y..y + CELL_HEIGHT)
        .flat_map(|y| (x..x + CELL_WIDTH).map(move |x| pixel(frame, x, y)))
        .collect()
}

fn assert_solid(pixels: &[[u8; 4]], color: [u8; 4]) {
    assert!(
        pixels.iter().all(|pixel| *pixel == color),
        "expected solid {color:?}"
    );
}

fn assert_ink(pixels: &[[u8; 4]], background: [u8; 4]) {
    assert!(
        pixels.iter().filter(|pixel| **pixel != background).count() > 8,
        "expected visible glyph ink"
    );
}
