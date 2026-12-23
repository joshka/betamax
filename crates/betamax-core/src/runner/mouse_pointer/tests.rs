use super::*;
use crate::ghostty::TextSettings;
use crate::runner::canvas::Canvas;
use crate::runner::caption::CaptionRenderer;
use crate::runner::settings::Settings;
use crate::tape::Tape;

const PLAIN: KeyModifiers = KeyModifiers {
    alt: false,
    ctrl: false,
    shift: false,
};
const CTRL: KeyModifiers = KeyModifiers {
    ctrl: true,
    ..PLAIN
};
const DOWN: MouseEvent = MouseEvent::Down(MouseButton::Left);
const UP: MouseEvent = MouseEvent::Up(MouseButton::Left);

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn pointer(style: PointerStyle) -> PointerState {
    let mut state = PointerState::default();
    state.configure(PointerSettings {
        style,
        ..PointerSettings::default()
    });
    state
}

fn move_to(column: u16, row: u16) -> MouseEvent {
    MouseEvent::Move { column, row }
}

fn settings(source: &str) -> crate::Result<PointerSettings> {
    Settings::from_tape(&Tape::parse(source)?).map(|settings| settings.presentation.pointer)
}

#[test]
fn settings_choose_style_and_color() {
    let style = |source: &str| settings(source).unwrap().style;
    assert_eq!(style("Set MousePointer Ring"), PointerStyle::Ring);
    assert_eq!(style("Set MousePointer DISC"), PointerStyle::Disc);
    assert_eq!(style("Set MousePointer off"), PointerStyle::Off);
    assert_eq!(settings("").unwrap().color, DEFAULT_MARKER_COLOR);
    assert_eq!(
        settings("Set MousePointerColor \"#102030\"").unwrap().color,
        rgb(0x10, 0x20, 0x30)
    );
}

#[test]
fn presets_choose_a_default_that_tapes_can_override() {
    for preset in ["Default", "Framed", "Bare", "Inset"] {
        let style = settings(&format!("Set Preset {preset}")).unwrap().style;
        assert_eq!(style, PointerStyle::Ring, "{preset}");
    }
    let old = |rest: &str| settings(&format!("{rest}\nSet Preset Default-0.1")).unwrap();
    assert_eq!(old("").style, PointerStyle::Off);
    assert_eq!(old("Set MousePointer Disc").style, PointerStyle::Disc);
}

#[test]
fn bad_settings_fail_before_the_run_wherever_they_appear() {
    for (line, expected) in [
        (
            "Set MousePointer Arrow",
            "expects Off, Ring, or Disc, got `Arrow`",
        ),
        (
            "Set MousePointer true",
            "expects Off, Ring, or Disc, got `true`",
        ),
        ("Set MousePointer 3", "expects Off, Ring, or Disc, got `3`"),
        ("Set MousePointerColor red", "\"#rrggbb\" color, got `red`"),
        ("Set MousePointerColor \"#12\"", "got `#12`"),
    ] {
        for source in [line.to_string(), format!("Type hi\n{line}")] {
            let error = settings(&source).unwrap_err().to_string();
            assert!(error.contains(expected), "{source}: {error}");
        }
    }
}

#[test]
fn pointer_appears_with_the_first_mouse_command_and_hides_when_idle() {
    let mut state = pointer(PointerStyle::Ring);
    assert_eq!(state.frame(), None);
    state.follow(move_to(3, 4), PLAIN, true);
    assert_eq!(state.frame().unwrap().at, (3.0, 4.0));
    state.advance(ms(1499));
    assert!(state.frame().is_some());
    state.advance(ms(1));
    assert_eq!(state.frame(), None);
    state.follow(move_to(5, 4), PLAIN, true);
    assert!(state.frame().is_some());
}

#[test]
fn pointer_stays_while_a_button_is_held() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(DOWN, PLAIN, true);
    state.follow(move_to(9, 9), PLAIN, true);
    state.advance(ms(10_000));
    let frame = state.frame().unwrap();
    assert!(frame.pressed);
    assert_eq!(frame.at, (9.0, 9.0));
    state.follow(UP, PLAIN, true);
    assert!(!state.frame().unwrap().pressed);
    state.advance(ms(1500));
    assert_eq!(state.frame(), None);
}

#[test]
fn an_idle_pointer_does_not_change_between_frames() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(DOWN, PLAIN, true);
    let held = state.frame();
    state.advance(ms(100));
    assert_eq!(state.frame(), held, "holding a button is a still image");
    state.follow(UP, PLAIN, true);
    let released = state.frame();
    state.advance(ms(399));
    assert_ne!(state.frame(), released, "the release fades");
    state.advance(ms(1));
    let settled = state.frame();
    state.advance(ms(500));
    assert_eq!(state.frame(), settled, "nothing changes once it has faded");
}

#[test]
fn quick_clicks_fade_independently_where_they_happened() {
    let mut state = pointer(PointerStyle::Ring);
    for column in [1, 2] {
        state.follow(move_to(column, 0), PLAIN, true);
        state.follow(DOWN, PLAIN, true);
        state.follow(UP, PLAIN, true);
        state.advance(ms(100));
    }
    let fades = state.frame().unwrap().fades;
    let expected = [((1.0, 0.0), ms(200)), ((2.0, 0.0), ms(100))];
    assert_eq!(fades, expected.map(|(at, age)| Fade { at, age }));
}

#[test]
fn hidden_commands_update_the_position_without_drawing() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(DOWN, CTRL, true);
    state.hide();
    assert_eq!(state.frame(), None);
    state.follow(move_to(7, 2), PLAIN, false);
    state.advance(ms(20));
    assert_eq!(state.frame(), None);
    // Recording again, with the button still held.
    state.follow(move_to(8, 2), PLAIN, true);
    let frame = state.frame().unwrap();
    assert_eq!((frame.at, frame.pressed), ((8.0, 2.0), true));
    assert_eq!(frame.label, None);
}

#[test]
fn style_and_color_change_partway_through() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(DOWN, PLAIN, true);
    let mut changed = state.settings;
    changed.color = rgb(1, 2, 3);
    state.configure(changed);
    assert_eq!(state.frame().unwrap().settings.color, rgb(1, 2, 3));

    changed.style = PointerStyle::Off;
    state.configure(changed);
    assert_eq!(state.frame(), None);
    state.follow(UP, PLAIN, true);
    changed.style = PointerStyle::Disc;
    state.configure(changed);
    assert_eq!(state.frame(), None, "waits for the next mouse command");
    state.follow(move_to(1, 1), PLAIN, true);
    assert_eq!(state.frame().unwrap().settings.style, PointerStyle::Disc);
}

#[test]
fn labels_name_what_the_marker_cannot_show() {
    let label = |event, modifiers| {
        let mut state = pointer(PointerStyle::Ring);
        state.follow(event, modifiers, true);
        state.frame().unwrap().label
    };
    let shift = KeyModifiers {
        shift: true,
        ..PLAIN
    };
    let scroll = MouseEvent::Scroll {
        direction: ScrollDirection::Down,
        count: 3,
    };
    let right = MouseEvent::Down(MouseButton::Right);
    let middle = MouseEvent::Down(MouseButton::Middle);
    assert_eq!(label(DOWN, PLAIN), None);
    assert_eq!(label(scroll, PLAIN), None);
    assert_eq!(label(right, PLAIN).as_deref(), Some("Right click"));
    assert_eq!(label(middle, PLAIN).as_deref(), Some("Middle click"));
    assert_eq!(label(DOWN, CTRL).as_deref(), Some("Ctrl+click"));
    assert_eq!(label(right, shift).as_deref(), Some("Shift+right click"));
    assert_eq!(label(scroll, shift).as_deref(), Some("Shift+scroll"));
}

#[test]
fn labels_last_900_ms_or_until_release() {
    let right = MouseButton::Right;
    let mut state = pointer(PointerStyle::Ring);
    state.follow(MouseEvent::Down(right), PLAIN, true);
    state.follow(MouseEvent::Up(right), PLAIN, true);
    state.advance(ms(899));
    assert!(state.frame().unwrap().label.is_some());
    state.advance(ms(1));
    assert_eq!(state.frame().unwrap().label, None);

    state.follow(MouseEvent::Down(right), PLAIN, true);
    state.advance(ms(2000));
    assert!(state.frame().unwrap().label.is_some());
    state.follow(MouseEvent::Up(right), PLAIN, true);
    state.advance(ms(1));
    assert_eq!(state.frame().unwrap().label, None);
}

#[test]
fn screenshots_show_the_last_click_in_full() {
    let mut state = pointer(PointerStyle::Off);
    state.follow(move_to(4, 5), PLAIN, false);
    assert!(!state.screenshot().pressed);
    state.follow(DOWN, CTRL, false);
    let held = state.screenshot();
    assert!(held.pressed);
    assert_eq!(
        held.settings.style,
        PointerStyle::Ring,
        "Off still shows it"
    );
    assert_eq!(held.label.as_deref(), Some("Ctrl+click"));
    state.follow(UP, CTRL, false);
    state.advance(ms(60_000));
    assert_eq!(state.screenshot(), held, "however long after the click");
    state.follow(move_to(6, 5), PLAIN, false);
    let moved = state.screenshot();
    assert_eq!((moved.pressed, moved.label), (false, None));
}

#[test]
fn resizing_keeps_the_pointer_in_the_grid() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(move_to(79, 23), PLAIN, true);
    state.clamp_to(40, 10);
    assert_eq!(state.frame().unwrap().at, (39.0, 9.0));
}

/// Draw one frame with cell `(0, 0)` at the top-left of a 10 by 6 cell canvas.
fn drawn(frame: &PointerFrame, background: RgbColor) -> (Canvas, TextSettings) {
    let text = TextSettings::default();
    let mut canvas =
        Canvas::new(text.cell_width() * 10, text.cell_height() * 6, background).unwrap();
    draw_pointer(
        &mut canvas,
        frame,
        (0, 0),
        &text,
        &mut CaptionRenderer::new(),
    );
    (canvas, text)
}

fn pixel(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
    let frame = canvas.clone().into_frame();
    let offset = y as usize * frame.stride + x as usize * 4;
    frame.pixels[offset..offset + 4].try_into().unwrap()
}

#[test]
fn the_arrow_tip_is_at_the_cell_center_on_any_theme() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(move_to(4, 2), PLAIN, true);
    for background in [rgb(0, 0, 0), rgb(255, 255, 255), rgb(30, 60, 200)] {
        let (canvas, text) = drawn(&state.frame().unwrap(), background);
        let x = text.cell_width() * 9 / 2;
        let y = text.cell_height() * 5 / 2;
        let quarter = text.cell_height() / 4;
        assert_eq!(pixel(&canvas, x + 2, y + quarter), [0x11, 0x11, 0x11, 255]);
        let above = pixel(&canvas, x, y - quarter * 2);
        assert_eq!(above, [background.r, background.g, background.b, 255]);
    }
}

#[test]
fn markers_use_the_configured_color() {
    for style in [PointerStyle::Ring, PointerStyle::Disc] {
        let mut state = pointer(style);
        state.settings.color = rgb(0, 255, 0);
        state.follow(move_to(4, 2), PLAIN, true);
        state.follow(DOWN, PLAIN, true);
        for background in [rgb(0, 0, 0), rgb(255, 255, 255)] {
            let (canvas, text) = drawn(&state.frame().unwrap(), background);
            // Up and left of the tip, where the arrow does not cover the marker.
            let reach = (text.cell_height() as f32 * 0.55 * 0.7) as u32;
            let x = text.cell_width() * 9 / 2 - reach;
            let y = text.cell_height() * 5 / 2 - reach;
            let [r, g, b, _] = pixel(&canvas, x, y);
            assert!(g > r.max(b), "{style:?} on {background:?}: {r},{g},{b}");
        }
    }
}

#[test]
fn drawing_is_clipped_by_the_image() {
    let right = MouseEvent::Down(MouseButton::Right);
    for (column, row) in [(0, 0), (9, 0), (0, 5), (9, 5), (200, 200)] {
        let mut state = pointer(PointerStyle::Ring);
        state.follow(move_to(column, row), PLAIN, true);
        state.follow(right, PLAIN, true);
        for direction in [ScrollDirection::Up, ScrollDirection::Left] {
            state.scroll = Some(Scroll {
                direction,
                age: ms(100),
            });
            drawn(&state.frame().unwrap(), rgb(0, 0, 0));
        }
    }
}

#[test]
fn the_pointer_is_opaque_over_a_transparent_margin() {
    let mut state = pointer(PointerStyle::Ring);
    state.follow(move_to(1, 1), PLAIN, true);
    let text = TextSettings::default();
    let mut canvas = Canvas::transparent(200, 200).unwrap();
    let frame = state.frame().unwrap();
    draw_pointer(
        &mut canvas,
        &frame,
        (0, 0),
        &text,
        &mut CaptionRenderer::new(),
    );
    let x = text.cell_width() * 3 / 2;
    let y = text.cell_height() * 3 / 2;
    let inside = pixel(&canvas, x + 2, y + text.cell_height() / 4);
    assert_eq!(inside, [0x11, 0x11, 0x11, 255]);
    assert_eq!(pixel(&canvas, 199, 199)[3], 0);
}
