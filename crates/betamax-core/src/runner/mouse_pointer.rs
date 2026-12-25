//! Mouse pointer and click markers drawn over recordings.
//!
//! The pointer follows tape mouse commands. It is presentation only: the program, terminal state,
//! assertions, and plain screenshots never see it. This module owns the settings and how long each
//! mark lasts in recorded time; its `draw` child owns the pixels.

mod draw;

use std::time::Duration;

pub(super) use draw::draw_pointer;
use libghostty_vt::color::Rgb as RgbColor;

use super::canvas::rgb;
use super::margin::parse_hex_color;
use crate::tape::{KeyModifiers, MouseButton, MouseEvent, ScrollDirection, Value};
use crate::{DiagnosticCode, Error, Result};

/// How long the pointer stays after the last mouse command.
const POINTER_LINGER: Duration = Duration::from_millis(1500);

/// How long a released click takes to fade.
const CLICK_FADE: Duration = Duration::from_millis(400);

/// How long wheel chevrons take to fade.
const SCROLL_FADE: Duration = Duration::from_millis(600);

/// Shortest time a label such as `Right click` stays up.
const LABEL_LINGER: Duration = Duration::from_millis(900);

/// Amber: visible on dark and light themes, and unlike the blue that many programs select with.
const DEFAULT_MARKER_COLOR: RgbColor = rgb(0xff, 0xa6, 0x1a);

/// `Set MousePointer` and `Set MousePointerColor`, which may change partway through a tape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PointerSettings {
    pub(super) style: PointerStyle,
    /// Color of click markers and wheel chevrons.
    pub(super) color: RgbColor,
}

impl Default for PointerSettings {
    fn default() -> Self {
        Self {
            style: PointerStyle::Off,
            color: DEFAULT_MARKER_COLOR,
        }
    }
}

/// How the pointer shows a pressed button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PointerStyle {
    /// Draw no pointer.
    Off,
    /// A ring while pressed, which expands and fades on release.
    Ring,
    /// A filled disc while pressed, which fades on release.
    Disc,
}

impl PointerSettings {
    /// Whether a `Set` key belongs to the pointer.
    pub(super) fn handles(key: &str) -> bool {
        matches!(key, "MousePointer" | "MousePointerColor")
    }

    /// Apply one pointer setting, from the header or partway through the tape.
    pub(super) fn set(&mut self, key: &str, value: &Value) -> Result<()> {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(value) => value.to_string(),
            Value::Duration(duration) => format!("{duration:?}"),
        };
        if key == "MousePointerColor" {
            self.color = parse_hex_color(&text).ok_or_else(|| {
                Error::new(
                    DiagnosticCode::InvalidSetting,
                    format!(
                        "Set MousePointerColor expects a quoted \"#rrggbb\" color, got `{text}`"
                    ),
                )
            })?;
            return Ok(());
        }
        self.style = match text.to_ascii_lowercase().as_str() {
            "off" => PointerStyle::Off,
            "ring" => PointerStyle::Ring,
            "disc" => PointerStyle::Disc,
            _ => {
                return Err(Error::new(
                    DiagnosticCode::InvalidSetting,
                    format!("Set MousePointer expects Off, Ring, or Disc, got `{text}`"),
                ))
            }
        };
        Ok(())
    }
}

/// A pointer position in cells. Whole numbers are cell centers; glides pass between them.
pub(super) type CellPoint = (f32, f32);

/// The pointer and its marks at one instant, stored with each captured frame.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PointerFrame {
    settings: PointerSettings,
    at: CellPoint,
    pressed: bool,
    fades: Vec<Fade>,
    scroll: Option<Scroll>,
    label: Option<String>,
}

/// A released click, left where the release happened.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fade {
    at: CellPoint,
    age: Duration,
}

/// Wheel chevrons, which stay beside the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scroll {
    direction: ScrollDirection,
    age: Duration,
}

/// Names an action that the marker alone cannot tell apart from a left click or plain scroll.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Label {
    text: String,
    remaining: Duration,
    /// Keeps the label up while this button is held.
    button: Option<MouseButton>,
}

/// The pointer as the tape has driven it, with mark lifetimes in recorded frame time.
///
/// Position and buttons are tracked even while nothing is drawn, so the pointer returns in the
/// right place after `Hide` or `Set MousePointer Off`.
#[derive(Debug, Default)]
pub(super) struct PointerState {
    settings: PointerSettings,
    at: CellPoint,
    held: Vec<MouseButton>,
    /// Time left before the pointer hides. Zero means hidden.
    remaining: Duration,
    fades: Vec<Fade>,
    scroll: Option<Scroll>,
    label: Option<Label>,
    /// Label text of the latest press, for screenshots taken after its label has expired.
    press_label: Option<String>,
    /// Whether the latest mouse command released a button.
    just_released: bool,
}

impl PointerState {
    /// Use new settings from now on. `Off` also removes whatever is on screen.
    pub(super) fn configure(&mut self, settings: PointerSettings) {
        self.settings = settings;
        if settings.style == PointerStyle::Off {
            self.hide();
        }
    }

    /// Stop drawing until the next recorded mouse command.
    pub(super) fn hide(&mut self) {
        self.remaining = Duration::ZERO;
        self.fades.clear();
        self.scroll = None;
        self.label = None;
    }

    /// Move the pointer. `recording` is whether frames are being captured.
    pub(super) fn move_to(&mut self, at: CellPoint, recording: bool) {
        self.at = at;
        self.just_released = false;
        self.reveal(recording);
    }

    /// Follow one mouse command that the terminal accepted.
    pub(super) fn follow(&mut self, event: MouseEvent, modifiers: KeyModifiers, recording: bool) {
        let drawn = self.reveal(recording);
        self.just_released = false;
        match event {
            MouseEvent::Move { column, row } => self.at = (f32::from(column), f32::from(row)),
            MouseEvent::Down(button) => {
                if !self.held.contains(&button) {
                    self.held.push(button);
                }
                self.press_label = press_label(button, modifiers);
                self.label = self.new_label(self.press_label.clone(), Some(button), drawn);
            }
            MouseEvent::Up(button) => {
                self.held.retain(|held| *held != button);
                self.just_released = true;
                if drawn {
                    self.fades.push(Fade {
                        at: self.at,
                        age: Duration::ZERO,
                    });
                }
            }
            MouseEvent::Scroll { direction, .. } => {
                self.scroll = drawn.then_some(Scroll {
                    direction,
                    age: Duration::ZERO,
                });
                let text = prefixed("scroll", modifiers);
                self.label = self.new_label(text, None, drawn);
            }
        }
    }

    /// Keep the pointer inside a resized grid, as the terminal does.
    pub(super) fn clamp_to(&mut self, columns: u16, rows: u16) {
        self.at.0 = self.at.0.min(f32::from(columns.saturating_sub(1)));
        self.at.1 = self.at.1.min(f32::from(rows.saturating_sub(1)));
    }

    /// Age the pointer and its marks by recorded frame time.
    pub(super) fn advance(&mut self, delay: Duration) {
        if self.held.is_empty() {
            self.remaining = self.remaining.saturating_sub(delay);
        }
        for fade in &mut self.fades {
            fade.age += delay;
        }
        self.fades.retain(|fade| fade.age < CLICK_FADE);
        self.scroll = self.scroll.take().and_then(|mut scroll| {
            scroll.age += delay;
            (scroll.age < SCROLL_FADE).then_some(scroll)
        });
        if let Some(label) = &mut self.label {
            label.remaining = label.remaining.saturating_sub(delay);
            let held = label
                .button
                .is_some_and(|button| self.held.contains(&button));
            if label.remaining.is_zero() && !held {
                self.label = None;
            }
        }
    }

    /// What a recorded frame draws now, or `None` while the pointer is hidden.
    pub(super) fn frame(&self) -> Option<PointerFrame> {
        (!self.remaining.is_zero()).then(|| PointerFrame {
            settings: self.settings,
            at: self.at,
            pressed: !self.held.is_empty(),
            fades: self.fades.clone(),
            scroll: self.scroll,
            label: self.label.as_ref().map(|label| label.text.clone()),
        })
    }

    /// What `Screenshot+Mouse` draws, whether or not the recording shows the pointer.
    ///
    /// A click that was just released keeps its full pressed marker, so the image does not depend
    /// on how long ago the click was.
    pub(super) fn screenshot(&self) -> PointerFrame {
        let mut settings = self.settings;
        if settings.style == PointerStyle::Off {
            settings.style = PointerStyle::Ring;
        }
        let pressed = !self.held.is_empty() || self.just_released;
        PointerFrame {
            settings,
            at: self.at,
            pressed,
            fades: Vec::new(),
            scroll: None,
            label: pressed.then(|| self.press_label.clone()).flatten(),
        }
    }

    /// Show the pointer for a new mouse command, if commands are being drawn at all.
    fn reveal(&mut self, recording: bool) -> bool {
        let drawn = recording && self.settings.style != PointerStyle::Off;
        if drawn {
            self.remaining = POINTER_LINGER;
        }
        drawn
    }

    fn new_label(
        &self,
        text: Option<String>,
        button: Option<MouseButton>,
        drawn: bool,
    ) -> Option<Label> {
        text.filter(|_| drawn).map(|text| Label {
            text,
            remaining: LABEL_LINGER,
            button,
        })
    }
}

/// Name a press, unless it is a plain left click.
fn press_label(button: MouseButton, modifiers: KeyModifiers) -> Option<String> {
    let (plain, action) = match button {
        MouseButton::Left => (None, "click"),
        MouseButton::Middle => (Some("Middle click"), "middle click"),
        MouseButton::Right => (Some("Right click"), "right click"),
    };
    prefixed(action, modifiers).or_else(|| plain.map(str::to_string))
}

/// Name an action by its modifiers, such as `Ctrl+click`, or `None` without any.
fn prefixed(action: &str, modifiers: KeyModifiers) -> Option<String> {
    let mut text = String::new();
    for (held, name) in [
        (modifiers.ctrl, "Ctrl+"),
        (modifiers.alt, "Alt+"),
        (modifiers.shift, "Shift+"),
    ] {
        if held {
            text.push_str(name);
        }
    }
    (!text.is_empty()).then(|| text + action)
}

#[cfg(test)]
mod tests;
