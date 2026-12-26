//! Key command encoding.
//!
//! Tape key names are logical keys such as `Enter`, `Ctrl+C`, or `Shift+Tab`. The PTY needs bytes,
//! and the right bytes depend on modes the program turned on: application cursor keys, xterm's
//! modifyOtherKeys, and the kitty keyboard protocol. This module gives the terminal engine's
//! encoder the live terminal, then supplies fallbacks for common control sequences that the encoder
//! leaves empty.

use libghostty_vt::key::{
    Action as GhosttyKeyAction, Encoder as GhosttyKeyEncoder, Event as GhosttyKeyEvent,
    Key as GhosttyKey, KittyKeyFlags, Mods as GhosttyMods, OptionAsAlt,
};
use libghostty_vt::Terminal;
use miette::miette;

use crate::tape::{Key, KeyCode, KeyModifiers};
use crate::trace::ByteSample;
use crate::Result;

/// How xterm's modifyOtherKeys mode 2 starts the sequence for a modified character.
const MODIFY_OTHER_KEYS_PREFIX: &[u8] = b"\x1b[27;";

/// Encode a parsed tape key into bytes suitable for writing to the PTY.
///
/// The bytes follow the modes `terminal` has on now, so call this for each press. Without a
/// terminal, every mode has its default.
///
/// This is for named key commands; [`text_bytes`] encodes the characters of `Type`.
pub(crate) fn key_bytes(key: &Key, terminal: Option<&Terminal<'_>>) -> Result<Vec<u8>> {
    let Key::Press { key, modifiers } = *key;
    let span = tracing::trace_span!(
        "ghostty_key_encode",
        key = ?key,
        modifiers = ?modifiers,
    );
    let _enter = span.enter();
    let mut encoder = encoder_for(terminal)?;
    let kitty = match terminal {
        Some(terminal) => !kitty_flags(terminal)?.is_empty(),
        None => false,
    };

    let typed = encode(&mut encoder, &character_event(key, modifiers)?)?;
    let mut bytes = if kitty || typed.starts_with(MODIFY_OTHER_KEYS_PREFIX) {
        typed
    } else {
        encode(&mut encoder, &legacy_event(key, modifiers)?)?
    };
    if bytes.is_empty() {
        tracing::trace!("terminal engine returned no key bytes; using fallback");
        bytes = fallback_key_bytes(key, modifiers);
    }
    tracing::trace!(
        kitty,
        bytes = bytes.len(),
        sample = %ByteSample(&bytes),
        "encoded key bytes",
    );
    Ok(bytes)
}

/// Encode the release of a key pressed earlier, if the program asked for release events.
///
/// Empty unless the kitty keyboard protocol's event reporting is on now.
pub(crate) fn key_release_bytes(key: &Key, terminal: &Terminal<'_>) -> Result<Vec<u8>> {
    if !kitty_flags(terminal)?.contains(KittyKeyFlags::REPORT_EVENTS) {
        return Ok(Vec::new());
    }
    let Key::Press { key, modifiers } = *key;
    let mut event = character_event(key, modifiers)?;
    event.set_action(GhosttyKeyAction::Release);
    encode(&mut encoder_for(Some(terminal))?, &event)
}

/// Encode one character of `Type`.
///
/// This is the character itself unless the kitty keyboard protocol is on and a key types it.
pub(crate) fn text_bytes(ch: char, terminal: &Terminal<'_>) -> Result<Vec<u8>> {
    match typed_key(ch) {
        Some(key) if !kitty_flags(terminal)?.is_empty() => key_bytes(&key, Some(terminal)),
        _ => Ok(ch.to_string().into_bytes()),
    }
}

/// The key that types a character, for printable ASCII.
///
/// Other text has no key on a US keyboard, so it goes to the program as an input method sends it:
/// as plain text, with no release.
pub(crate) fn typed_key(ch: char) -> Option<Key> {
    (ch == ' ' || ch.is_ascii_graphic()).then(|| Key::Press {
        key: KeyCode::Char(ch),
        modifiers: KeyModifiers::default(),
    })
}

/// Create an encoder for the modes `terminal` has on.
fn encoder_for(terminal: Option<&Terminal<'_>>) -> Result<GhosttyKeyEncoder<'static>> {
    let mut encoder = GhosttyKeyEncoder::new()
        .map_err(|error| miette!("failed to create key encoder: {error}"))?;
    if let Some(terminal) = terminal {
        encoder.set_options_from_terminal(terminal);
    }
    // Reading the terminal resets the Option setting. A tape's `Alt` always means Alt, on macOS
    // too, and always sends an ESC prefix in the legacy encoding.
    encoder
        .set_alt_esc_prefix(true)
        .set_macos_option_as_alt(OptionAsAlt::True);
    Ok(encoder)
}

fn kitty_flags(terminal: &Terminal<'_>) -> Result<KittyKeyFlags> {
    Ok(terminal
        .kitty_keyboard_flags()
        .map_err(|error| miette!("failed to read keyboard modes: {error}"))?)
}

fn encode(encoder: &mut GhosttyKeyEncoder<'_>, event: &GhosttyKeyEvent<'_>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    encoder
        .encode_to_vec(event, &mut bytes)
        .map_err(|error| miette!("failed to encode key: {error}"))?;
    Ok(bytes)
}

/// Build the event for the default encoding.
///
/// Ctrl and Alt combinations omit their character. With it, the engine would send `Ctrl+I` and
/// `Ctrl+M` as `CSI u` sequences that few programs expect unless they asked for them.
fn legacy_event(key: KeyCode, modifiers: KeyModifiers) -> Result<GhosttyKeyEvent<'static>> {
    let mut event = press_event(ghostty_key(key), ghostty_mods(modifiers))?;
    if let Some(text) = key_text(key, modifiers) {
        event.set_utf8(Some(text));
    }
    Ok(event)
}

/// Build the event for encodings that name the character as well as its modifiers.
fn character_event(key: KeyCode, modifiers: KeyModifiers) -> Result<GhosttyKeyEvent<'static>> {
    let typed = match key {
        KeyCode::Char(ch) => TypedCharacter::new(ch, modifiers),
        KeyCode::Space => TypedCharacter {
            text: ' ',
            unshifted: ' ',
            shift: modifiers.shift,
        },
        _ => return press_event(ghostty_key(key), ghostty_mods(modifiers)),
    };
    let mods = ghostty_mods(KeyModifiers {
        shift: typed.shift,
        ..modifiers
    });
    let mut event = press_event(ghostty_key(KeyCode::Char(typed.unshifted)), mods)?;
    event
        .set_utf8(Some(typed.text))
        .set_unshifted_codepoint(typed.unshifted);
    if typed.text != typed.unshifted {
        // Shift already changed the character, so `Shift+a` types `A` rather than a shortcut.
        event.set_consumed_mods(GhosttyMods::SHIFT);
    }
    Ok(event)
}

fn press_event(key: GhosttyKey, mods: GhosttyMods) -> Result<GhosttyKeyEvent<'static>> {
    let mut event =
        GhosttyKeyEvent::new().map_err(|error| miette!("failed to create key event: {error}"))?;
    event
        .set_action(GhosttyKeyAction::Press)
        .set_key(key)
        .set_mods(mods);
    Ok(event)
}

/// The key press that types a character on a US keyboard.
struct TypedCharacter {
    text: char,
    unshifted: char,
    shift: bool,
}

impl TypedCharacter {
    /// Work out the key, and whether Shift is held, for a character named in a tape.
    ///
    /// `Ctrl+C` conventionally means Ctrl and the C key without Shift, so a capital only implies
    /// Shift without Ctrl. That matches the default encoding, where `Alt+F` sends `ESC F`, which
    /// programs read as Alt+Shift+F.
    fn new(ch: char, modifiers: KeyModifiers) -> Self {
        if ch.is_ascii_alphabetic() {
            let shift = modifiers.shift || (ch.is_ascii_uppercase() && !modifiers.ctrl);
            let unshifted = ch.to_ascii_lowercase();
            return Self {
                text: if shift {
                    ch.to_ascii_uppercase()
                } else {
                    unshifted
                },
                unshifted,
                shift,
            };
        }
        if let Some((unshifted, _)) = US_SHIFTED.iter().find(|(_, shifted)| *shifted == ch) {
            return Self {
                text: ch,
                unshifted: *unshifted,
                shift: true,
            };
        }
        let shifted = US_SHIFTED
            .iter()
            .find(|(unshifted, _)| modifiers.shift && *unshifted == ch);
        Self {
            text: shifted.map_or(ch, |(_, shifted)| *shifted),
            unshifted: ch,
            shift: modifiers.shift,
        }
    }
}

/// Unshifted and shifted characters of the non-letter keys on a US keyboard.
const US_SHIFTED: [(char, char); 21] = [
    ('`', '~'),
    ('1', '!'),
    ('2', '@'),
    ('3', '#'),
    ('4', '$'),
    ('5', '%'),
    ('6', '^'),
    ('7', '&'),
    ('8', '*'),
    ('9', '('),
    ('0', ')'),
    ('-', '_'),
    ('=', '+'),
    ('[', '{'),
    (']', '}'),
    ('\\', '|'),
    (';', ':'),
    ('\'', '"'),
    (',', '<'),
    ('.', '>'),
    ('/', '?'),
];

/// Convert the tape key code to libghostty-vt's key enum.
///
/// Unsupported future key codes intentionally become `Unidentified`; the fallback path may still
/// know how to encode some of them.
fn ghostty_key(key: KeyCode) -> GhosttyKey {
    match key {
        KeyCode::Backspace => GhosttyKey::Backspace,
        KeyCode::Delete => GhosttyKey::Delete,
        KeyCode::Down => GhosttyKey::ArrowDown,
        KeyCode::End => GhosttyKey::End,
        KeyCode::Enter => GhosttyKey::Enter,
        KeyCode::Escape => GhosttyKey::Escape,
        KeyCode::Function(1) => GhosttyKey::F1,
        KeyCode::Function(2) => GhosttyKey::F2,
        KeyCode::Function(3) => GhosttyKey::F3,
        KeyCode::Function(4) => GhosttyKey::F4,
        KeyCode::Function(5) => GhosttyKey::F5,
        KeyCode::Function(6) => GhosttyKey::F6,
        KeyCode::Function(7) => GhosttyKey::F7,
        KeyCode::Function(8) => GhosttyKey::F8,
        KeyCode::Function(9) => GhosttyKey::F9,
        KeyCode::Function(10) => GhosttyKey::F10,
        KeyCode::Function(11) => GhosttyKey::F11,
        KeyCode::Function(12) => GhosttyKey::F12,
        KeyCode::Function(13) => GhosttyKey::F13,
        KeyCode::Function(14) => GhosttyKey::F14,
        KeyCode::Function(15) => GhosttyKey::F15,
        KeyCode::Function(16) => GhosttyKey::F16,
        KeyCode::Function(17) => GhosttyKey::F17,
        KeyCode::Function(18) => GhosttyKey::F18,
        KeyCode::Function(19) => GhosttyKey::F19,
        KeyCode::Function(20) => GhosttyKey::F20,
        KeyCode::Function(21) => GhosttyKey::F21,
        KeyCode::Function(22) => GhosttyKey::F22,
        KeyCode::Function(23) => GhosttyKey::F23,
        KeyCode::Function(24) => GhosttyKey::F24,
        KeyCode::Function(25) => GhosttyKey::F25,
        KeyCode::Function(_) => GhosttyKey::Unidentified,
        KeyCode::Home => GhosttyKey::Home,
        KeyCode::Insert => GhosttyKey::Insert,
        KeyCode::Left => GhosttyKey::ArrowLeft,
        KeyCode::PageDown => GhosttyKey::PageDown,
        KeyCode::PageUp => GhosttyKey::PageUp,
        KeyCode::Right => GhosttyKey::ArrowRight,
        KeyCode::Space => GhosttyKey::Space,
        KeyCode::Tab => GhosttyKey::Tab,
        KeyCode::Up => GhosttyKey::ArrowUp,
        KeyCode::Char(ch) => ghostty_char_key(ch),
    }
}

/// Map a single character to a Ghostty physical/logical key when possible.
///
/// Unknown Unicode characters are returned as `Unidentified`. Plain text input should normally use
/// `Type`; single-character key commands mostly exist for modified ASCII keys.
fn ghostty_char_key(ch: char) -> GhosttyKey {
    match ch.to_ascii_uppercase() {
        'A' => GhosttyKey::A,
        'B' => GhosttyKey::B,
        'C' => GhosttyKey::C,
        'D' => GhosttyKey::D,
        'E' => GhosttyKey::E,
        'F' => GhosttyKey::F,
        'G' => GhosttyKey::G,
        'H' => GhosttyKey::H,
        'I' => GhosttyKey::I,
        'J' => GhosttyKey::J,
        'K' => GhosttyKey::K,
        'L' => GhosttyKey::L,
        'M' => GhosttyKey::M,
        'N' => GhosttyKey::N,
        'O' => GhosttyKey::O,
        'P' => GhosttyKey::P,
        'Q' => GhosttyKey::Q,
        'R' => GhosttyKey::R,
        'S' => GhosttyKey::S,
        'T' => GhosttyKey::T,
        'U' => GhosttyKey::U,
        'V' => GhosttyKey::V,
        'W' => GhosttyKey::W,
        'X' => GhosttyKey::X,
        'Y' => GhosttyKey::Y,
        'Z' => GhosttyKey::Z,
        '0' => GhosttyKey::Digit0,
        '1' => GhosttyKey::Digit1,
        '2' => GhosttyKey::Digit2,
        '3' => GhosttyKey::Digit3,
        '4' => GhosttyKey::Digit4,
        '5' => GhosttyKey::Digit5,
        '6' => GhosttyKey::Digit6,
        '7' => GhosttyKey::Digit7,
        '8' => GhosttyKey::Digit8,
        '9' => GhosttyKey::Digit9,
        '-' => GhosttyKey::Minus,
        '=' => GhosttyKey::Equal,
        '[' => GhosttyKey::BracketLeft,
        ']' => GhosttyKey::BracketRight,
        '\\' => GhosttyKey::Backslash,
        ';' => GhosttyKey::Semicolon,
        '\'' => GhosttyKey::Quote,
        ',' => GhosttyKey::Comma,
        '.' => GhosttyKey::Period,
        '/' => GhosttyKey::Slash,
        '`' => GhosttyKey::Backquote,
        _ => GhosttyKey::Unidentified,
    }
}

/// Convert tape modifiers into libghostty-vt modifier flags.
fn ghostty_mods(modifiers: KeyModifiers) -> GhosttyMods {
    let mut mods = GhosttyMods::empty();
    if modifiers.alt {
        mods |= GhosttyMods::ALT;
    }
    if modifiers.ctrl {
        mods |= GhosttyMods::CTRL;
    }
    if modifiers.shift {
        mods |= GhosttyMods::SHIFT;
    }
    mods
}

/// Provide UTF-8 text for unmodified printable keys.
///
/// Ctrl and Alt combinations intentionally omit text because the encoder or fallback should produce
/// terminal control sequences instead of literal characters.
fn key_text(key: KeyCode, modifiers: KeyModifiers) -> Option<String> {
    match key {
        KeyCode::Char(ch) if !modifiers.ctrl && !modifiers.alt => Some(ch.to_string()),
        KeyCode::Space if !modifiers.ctrl && !modifiers.alt => Some(" ".to_string()),
        _ => None,
    }
}

/// Encode common keys when libghostty-vt does not produce bytes.
///
/// These fallbacks cover the terminal cases users expect from tapes: control-letter bytes, Alt as
/// ESC prefix, Enter carriage return, tabs, backspace, and Escape. Unknown combinations return an
/// empty byte vector rather than guessing an incorrect sequence.
fn fallback_key_bytes(key: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
    match (key, modifiers) {
        (
            KeyCode::Char(ch),
            KeyModifiers {
                ctrl: true, alt, ..
            },
        ) => {
            let mut bytes = if ch.is_ascii_alphabetic() {
                vec![(ch.to_ascii_uppercase() as u8).saturating_sub(b'@')]
            } else {
                Vec::new()
            };
            if alt {
                bytes.insert(0, 0x1b);
            }
            bytes
        }
        (KeyCode::Char(ch), KeyModifiers { alt: true, .. }) => {
            let mut bytes = vec![0x1b];
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            bytes
        }
        (KeyCode::Enter, _) => b"\r".to_vec(),
        (KeyCode::Tab, KeyModifiers { shift: true, .. }) => b"\x1b[Z".to_vec(),
        (KeyCode::Tab, _) => b"\t".to_vec(),
        (KeyCode::Backspace, _) => b"\x7f".to_vec(),
        (KeyCode::Escape, _) => b"\x1b".to_vec(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tape::Command;
    use crate::Tape;

    /// Encode a key as written in a tape, after the program wrote `modes`.
    fn press(modes: &str, name: &str) -> String {
        let mut terminal = Terminal::new(20, 5).unwrap();
        terminal.vt_write(modes.as_bytes());
        let tape = Tape::parse(name).unwrap();
        let [Command::Key { key, .. }] = tape.commands.as_slice() else {
            panic!("{name} is not one key command");
        };
        let bytes = key_bytes(key, Some(&terminal)).unwrap();
        if modes.is_empty() {
            assert_eq!(bytes, key_bytes(key, None).unwrap(), "{name}");
        }
        bytes.escape_ascii().to_string()
    }

    #[track_caller]
    fn assert_keys(modes: &str, expected: &[(&str, &str)]) {
        for (name, bytes) in expected {
            assert_eq!(press(modes, name), *bytes, "{name} after {modes:?}");
        }
    }

    #[test]
    fn default_modes_use_the_legacy_encoding() {
        assert_keys(
            "",
            &[
                ("Enter", r"\r"),
                ("Tab", r"\t"),
                ("Shift+Tab", r"\x1b[Z"),
                ("Backspace", r"\x7f"),
                ("Escape", r"\x1b"),
                ("Up", r"\x1b[A"),
                ("Ctrl+Up", r"\x1b[1;5A"),
                ("Home", r"\x1b[H"),
                ("Ctrl+C", r"\x03"),
                ("Ctrl+I", r"\t"),
                ("Ctrl+M", r"\r"),
                ("Alt+f", r"\x1bf"),
                ("Alt+F", r"\x1bF"),
                ("Ctrl+Alt+X", r"\x1b\x18"),
            ],
        );
    }

    #[test]
    fn application_cursor_keys_change_unmodified_cursor_keys() {
        assert_keys(
            "\x1b[?1h",
            &[
                ("Up", r"\x1bOA"),
                ("Left", r"\x1bOD"),
                ("Home", r"\x1bOH"),
                ("End", r"\x1bOF"),
                ("Ctrl+Up", r"\x1b[1;5A"),
                ("Alt+f", r"\x1bf"),
            ],
        );
        assert_keys("\x1b[?1h\x1b[?1l", &[("Up", r"\x1b[A")]);
    }

    #[test]
    fn backarrow_mode_changes_backspace() {
        assert_keys("\x1b[?67h", &[("Backspace", r"\x08")]);
    }

    #[test]
    fn kitty_disambiguation_names_modified_keys() {
        assert_keys(
            "\x1b[>1u",
            &[
                ("Ctrl+I", r"\x1b[105;5u"),
                ("Tab", r"\t"),
                ("Enter", r"\r"),
                ("Shift+Enter", r"\x1b[13;2u"),
                ("Shift+Tab", r"\x1b[9;2u"),
                ("Escape", r"\x1b[27u"),
                ("Ctrl+c", r"\x1b[99;5u"),
                ("Ctrl+C", r"\x1b[99;5u"),
                ("Ctrl+Shift+C", r"\x1b[99;6u"),
                ("Alt+f", r"\x1b[102;3u"),
                ("Alt+F", r"\x1b[102;4u"),
                ("Ctrl+?", r"\x1b[47;6u"),
                ("Ctrl+Space", r"\x1b[32;5u"),
                ("Shift+a", "A"),
                ("Shift+Space", r"\x1b[32;2u"),
                ("Up", r"\x1b[A"),
            ],
        );
        assert_keys("\x1b[>1u\x1b[<u", &[("Ctrl+I", r"\t")]);
    }

    #[test]
    fn kitty_report_all_keys_encodes_every_key() {
        assert_keys(
            "\x1b[>9u",
            &[
                ("Tab", r"\x1b[9u"),
                ("Enter", r"\x1b[13u"),
                ("Space", r"\x1b[32u"),
            ],
        );
    }

    fn terminal(modes: &str) -> Terminal<'static> {
        let mut terminal = Terminal::new(20, 5).unwrap();
        terminal.vt_write(modes.as_bytes());
        terminal
    }

    fn release(modes: &str, key: KeyCode, ctrl: bool) -> String {
        let key = Key::Press {
            key,
            modifiers: KeyModifiers {
                ctrl,
                ..KeyModifiers::default()
            },
        };
        let bytes = key_release_bytes(&key, &terminal(modes)).unwrap();
        bytes.escape_ascii().to_string()
    }

    #[test]
    fn releases_need_event_reporting() {
        for modes in ["", "\x1b[>1u", "\x1b[>13u", "\x1b[>3u\x1b[<u"] {
            assert_eq!(release(modes, KeyCode::Up, false), "", "{modes:?}");
        }
        let events = "\x1b[>3u";
        assert_eq!(release(events, KeyCode::Up, false), r"\x1b[1;1:3A");
        assert_eq!(release(events, KeyCode::Char('w'), false), r"\x1b[119;1:3u");
        assert_eq!(release(events, KeyCode::Char('W'), false), r"\x1b[119;2:3u");
        assert_eq!(release(events, KeyCode::Char('C'), true), r"\x1b[99;5:3u");
        // Enter, Tab, and Backspace report releases only when every key is an escape code.
        assert_eq!(release(events, KeyCode::Enter, false), "");
        assert_eq!(release("\x1b[>11u", KeyCode::Enter, false), r"\x1b[13;1:3u");
    }

    #[test]
    fn typed_text_becomes_escape_codes_only_when_asked() {
        let typed = |modes: &str, text: &str| -> String {
            let terminal = terminal(modes);
            let bytes: Vec<u8> = text
                .chars()
                .flat_map(|ch| text_bytes(ch, &terminal).unwrap())
                .collect();
            String::from_utf8(bytes).unwrap()
        };
        let text = "aB ?~é界\n\t";
        for modes in ["", "\x1b[>1u", "\x1b[>3u", "\x1b[>4;2m"] {
            assert_eq!(typed(modes, text), text, "{modes:?}");
        }
        assert_eq!(
            typed("\x1b[>9u", text),
            "\x1b[97u\x1b[98;2u\x1b[32u\x1b[47;2u\x1b[96;2ué界\n\t"
        );
        // Flag 16 adds the text, so a program need not know the keyboard layout.
        assert_eq!(typed("\x1b[>25u", "?"), "\x1b[47;2;63u");
    }

    #[test]
    fn modify_other_keys_names_modified_characters() {
        assert_keys(
            "\x1b[>4;2m",
            &[
                ("Ctrl+I", r"\x1b[27;5;105~"),
                ("Ctrl+C", r"\x1b[27;5;99~"),
                ("Alt+f", r"\x1b[27;3;102~"),
                ("Tab", r"\t"),
                ("Up", r"\x1b[A"),
            ],
        );
    }
}
