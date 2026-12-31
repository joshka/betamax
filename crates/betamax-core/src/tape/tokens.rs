//! Tape line tokenization.
//!
//! Words follow shell-like rules: whitespace separates words, single quotes keep text literally,
//! double quotes and backslashes escape as in a POSIX shell, and `#` at the start of a word
//! comments out the rest of the line.
//!
//! Regex literals are the exception. After a wait command or `Set WaitPattern`, an unquoted word
//! starting with `/` is kept exactly as written up to a closing `/` at the end of a word, as VHS
//! does. Backslashes survive, so `/v[0-9]+\.[0-9]+/` matches a literal dot, and spaces stay
//! inside the pattern, so `/build ok/` is one word. A `/` preceded by an odd number of
//! backslashes does not close the literal.
//!
//! As in VHS, `Set Theme` also takes an unquoted `{...}` object on one line.
//!
//! As in VHS, a command that takes a string may be followed directly by it: `Type"text"`.
//!
//! VHS also quotes strings with backticks. A backtick at the start of a word opens a string that is
//! kept exactly as written up to the next backtick. Inside a word it is an ordinary character, so
//! `` Ctrl+` `` is a key.

use std::fmt;
use std::ops::Deref;

/// A quote opened on a tape line was never closed.
#[derive(Debug)]
pub(super) struct UnclosedQuote;

impl fmt::Display for UnclosedQuote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("missing closing quote")
    }
}

/// One word of a tape line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Token {
    /// The word after quotes and escapes are removed.
    pub(super) text: String,
    /// Whether the word used quotes or backslash escapes. Such a word is always text, never a
    /// command, so `Wait+Screen "Enter"` waits for `Enter` instead of pressing it.
    pub(super) quoted: bool,
    /// Set when the whole word is an unquoted regex argument with trailing flags, `/ready/i`.
    pub(super) flagged_regex: Option<FlaggedRegex>,
}

/// A `/pattern/flags` argument, which Betamax does not read as a regex literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FlaggedRegex {
    /// The argument as written, such as `/ready/i`.
    pub(super) written: String,
    /// The regex literal that means the same thing, such as `/(?i)ready/`.
    pub(super) suggestion: String,
}

impl Deref for Token {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

/// Split one tape line into words.
pub(super) fn split_line(line: &str) -> Result<Vec<Token>, UnclosedQuote> {
    let mut tokens = Vec::new();
    // Raw spellings of the words so far; a quoted `"Wait"` is not a wait command.
    let mut raw_words = Vec::new();
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches(is_separator);
        if rest.is_empty() || rest.starts_with('#') {
            break;
        }
        let (token, len) = next_token(&raw_words, rest)?;
        tokens.push(token);
        raw_words.push(&rest[..len]);
        rest = &rest[len..];
    }
    Ok(tokens)
}

/// Read the word at the start of `rest`, returning it and its source length.
fn next_token(raw_words: &[&str], rest: &str) -> Result<(Token, usize), UnclosedQuote> {
    let literal_len = regex_literal_len(rest)
        .filter(|_| expects_regex(raw_words))
        .or_else(|| theme_object_len(rest).filter(|_| raw_words.ends_with(&["Set", "Theme"])))
        .or_else(|| command_before_string_len(rest));
    if let Some(len) = literal_len {
        let token = Token {
            text: rest[..len].to_string(),
            quoted: false,
            flagged_regex: None,
        };
        return Ok((token, len));
    }
    if let Some(string) = backtick_string(rest)? {
        let token = Token {
            text: string.to_string(),
            quoted: true,
            flagged_regex: None,
        };
        return Ok((token, string.len() + 2));
    }
    let (text, len) = shell_word(rest)?;
    let token = Token {
        text,
        quoted: rest[..len].contains(['\'', '"', '\\']),
        flagged_regex: flagged_regex(rest)
            .filter(|regex| expects_regex(raw_words) && regex.written.len() == len),
    };
    Ok((token, len))
}

/// Move the flags of the first `/pattern/flags` regex argument on `line` inside its pattern.
///
/// Returns the argument and the corrected line. Unlike [`split_line`], this also finds patterns
/// that contain spaces or quote characters, which otherwise split into several words.
pub(super) fn correct_flagged_regex(line: &str) -> Option<(FlaggedRegex, String)> {
    let mut raw_words = Vec::new();
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches(is_separator);
        if rest.is_empty() || rest.starts_with('#') {
            return None;
        }
        if expects_regex(&raw_words) && regex_literal_len(rest).is_none() {
            if let Some(regex) = flagged_regex(rest) {
                let before = &line[..line.len() - rest.len()];
                let after = &rest[regex.written.len()..];
                let corrected = format!("{before}{}{after}", regex.suggestion);
                return Some((regex, corrected));
            }
        }
        let (_, len) = next_token(&raw_words, rest).ok()?;
        raw_words.push(&rest[..len]);
        rest = &rest[len..];
    }
}

fn is_separator(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n')
}

/// Whether the next word is a regex argument: after `Wait`, `Wait+Line`, or `Wait+Screen` (with
/// any `@duration`, attached or as its own word), or after `Set WaitPattern`.
fn expects_regex(raw_words: &[&str]) -> bool {
    let is_wait = |name: &str| name == "Wait" || name.starts_with("Wait+");
    match raw_words {
        [.., "Set", "WaitPattern"] => true,
        [.., wait, speed] if speed.starts_with('@') => is_wait(wait),
        [.., last] => is_wait(last.split_once('@').map_or(*last, |(name, _)| name)),
        [] => false,
    }
}

/// Length of an unquoted `{...}` theme object at the start of `text`, if it closes on this line.
///
/// Themes are flat JSON objects, so as in VHS the first `}` closes the object.
fn theme_object_len(text: &str) -> Option<usize> {
    text.strip_prefix('{')?.find('}').map(|index| index + 2)
}

/// Contents of a backtick string at the start of `text`.
///
/// A backtick on its own, with no other after it, is a key and not an unclosed string.
fn backtick_string(text: &str) -> Result<Option<&str>, UnclosedQuote> {
    let Some(body) = text.strip_prefix('`') else {
        return Ok(None);
    };
    if let Some((string, _)) = body.split_once('`') {
        return Ok(Some(string));
    }
    if body.is_empty() || body.starts_with(is_separator) {
        return Ok(None);
    }
    Err(UnclosedQuote)
}

/// Length of a string-taking command written directly before its quoted string.
fn command_before_string_len(text: &str) -> Option<usize> {
    let len = text.find(|ch| is_separator(ch) || matches!(ch, '"' | '\'' | '`' | '\\'))?;
    let name = text[..len].split('@').next()?;
    let takes_string = matches!(
        name,
        "Type" | "Output" | "Require" | "Copy" | "Source" | "Screenshot" | "Screenshot+Mouse"
    );
    (takes_string && text[len..].starts_with(['"', '\'', '`'])).then_some(len)
}

/// Length of a `/regex/` literal at the start of `text`, if it has a closing `/` at a word end.
///
/// Without one, the word is not a regex literal and normal word rules apply.
fn regex_literal_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix('/')?;
    let mut escaped = false;
    for (index, ch) in body.char_indices() {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '/' => {
                let end = 1 + index + 1;
                if text[end..].chars().next().is_none_or(is_separator) {
                    return Some(end);
                }
            }
            _ => {}
        }
    }
    None
}

/// Read a `/pattern/flags` argument at the start of `text`.
///
/// Flags are the common JavaScript and Perl ones. `i`, `m`, `s`, and `x` have inline forms; `g`,
/// `u`, and `y` make no difference to a wait, so the suggestion drops them. A second unescaped `/`
/// inside the pattern means a path such as `/usr/local/m`, not a flagged regex.
fn flagged_regex(text: &str) -> Option<FlaggedRegex> {
    let body = text.strip_prefix('/')?;
    let mut escaped = false;
    let close = body.find(|ch| {
        let closes = ch == '/' && !escaped;
        escaped = ch == '\\' && !escaped;
        closes
    })?;
    let (pattern, flags) = (&body[..close], &body[close + 1..]);
    let flags = &flags[..flags.find(is_separator).unwrap_or(flags.len())];
    if pattern.is_empty() || flags.is_empty() || !flags.chars().all(|ch| "gimsuxy".contains(ch)) {
        return None;
    }
    let inline: String = "imsx".chars().filter(|&ch| flags.contains(ch)).collect();
    let suggestion = if inline.is_empty() {
        format!("/{pattern}/")
    } else {
        format!("/(?{inline}){pattern}/")
    };
    Some(FlaggedRegex {
        written: format!("/{pattern}/{flags}"),
        suggestion,
    })
}

/// Read one shell-quoted word from the start of `text`, returning it and its source length.
///
/// This matches `shell_words::split` for a single word.
fn shell_word(text: &str) -> Result<(String, usize), UnclosedQuote> {
    enum State {
        Unquoted,
        Backslash,
        SingleQuoted,
        DoubleQuoted,
        DoubleQuotedBackslash,
    }

    let mut word = String::new();
    let mut state = State::Unquoted;
    for (index, ch) in text.char_indices() {
        state = match state {
            State::Unquoted => match ch {
                _ if is_separator(ch) => return Ok((word, index)),
                '\'' => State::SingleQuoted,
                '"' => State::DoubleQuoted,
                '\\' => State::Backslash,
                _ => {
                    word.push(ch);
                    State::Unquoted
                }
            },
            State::Backslash => {
                if ch != '\n' {
                    word.push(ch);
                }
                State::Unquoted
            }
            State::SingleQuoted => match ch {
                '\'' => State::Unquoted,
                _ => {
                    word.push(ch);
                    State::SingleQuoted
                }
            },
            State::DoubleQuoted => match ch {
                '"' => State::Unquoted,
                '\\' => State::DoubleQuotedBackslash,
                _ => {
                    word.push(ch);
                    State::DoubleQuoted
                }
            },
            State::DoubleQuotedBackslash => {
                match ch {
                    '\n' => {}
                    '$' | '`' | '"' | '\\' => word.push(ch),
                    _ => {
                        word.push('\\');
                        word.push(ch);
                    }
                }
                State::DoubleQuoted
            }
        };
    }
    match state {
        State::Unquoted => {}
        State::Backslash => word.push('\\'),
        State::SingleQuoted | State::DoubleQuoted | State::DoubleQuotedBackslash => {
            return Err(UnclosedQuote)
        }
    }
    Ok((word, text.len()))
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    /// Characters that need quoting or escaping outside a backtick string.
    const SPECIAL_CHARACTERS: &str = r#"" ' \ #"#;

    fn split(line: &str) -> Vec<String> {
        split_line(line)
            .unwrap()
            .into_iter()
            .map(|token| token.text)
            .collect()
    }

    #[rstest]
    #[case::double_quotes(r#"Type "echo hi" Enter"#)]
    #[case::adjacent_single_quotes("Type 'it''s'")]
    #[case::escapes_in_double_quotes(r#"Type "a \"b\" \$c \d""#)]
    #[case::unquoted_escapes(r"Type e\ f g\\h /x\.y/")]
    #[case::trailing_backslash(r"Type trailing\")]
    #[case::empty_string(r#"Caption "" Enter"#)]
    #[case::comment("Enter # trailing comment")]
    #[case::hash_inside_a_word("Type a#b")]
    #[case::quoted_hash("Type '#'")]
    #[case::tabs("Type\t'tab'  separated")]
    #[case::quoted_regex(r"Wait '/a\.b/'")]
    #[case::regex_after_quoted_wait(r#"Type "Wait" /a\.b/"#)]
    #[case::path_after_wait("Wait /tmp/file Enter")]
    fn matches_shell_words_outside_regex_literals(#[case] line: &str) {
        assert_eq!(split(line), shell_words::split(line).unwrap());
    }

    #[test]
    fn keeps_wait_regex_literals_as_written() {
        assert_eq!(
            split(r"Wait+Screen /v[0-9]+\.[0-9]+/ Enter"),
            [r"Wait+Screen", r"/v[0-9]+\.[0-9]+/", "Enter"]
        );
        assert_eq!(
            split(r"Wait@5s /build ok/ Wait+Line /it's\s+done/"),
            ["Wait@5s", "/build ok/", "Wait+Line", r"/it's\s+done/"]
        );
        assert_eq!(split(r"Wait @5s /a b/"), ["Wait", "@5s", "/a b/"]);
        assert_eq!(
            split(r"Set WaitPattern /\$ $/"),
            ["Set", "WaitPattern", r"/\$ $/"]
        );
    }

    #[test]
    fn closes_regex_literals_only_at_an_unescaped_slash_ending_a_word() {
        assert_eq!(split(r"Wait /a\/ b/ Enter"), ["Wait", r"/a\/ b/", "Enter"]);
        assert_eq!(split(r"Wait /a\\/ Enter"), ["Wait", r"/a\\/", "Enter"]);
        assert_eq!(
            split("Wait /usr/bin/ Enter"),
            ["Wait", "/usr/bin/", "Enter"]
        );
        assert_eq!(split("Wait /a b/c/"), ["Wait", "/a b/c/"]);
    }

    #[rstest]
    #[case("/^ready/m", "/(?m)^ready/")]
    #[case("/ready/gi Enter", "/(?i)ready/")]
    #[case("/ready/g", "/ready/")]
    #[case(r"/a\/\d+ b/smi", r"/(?ims)a\/\d+ b/")]
    fn suggests_inline_forms_for_trailing_regex_flags(
        #[case] text: &str,
        #[case] suggestion: &str,
    ) {
        assert_eq!(flagged_regex(text).unwrap().suggestion, suggestion);
    }

    #[rstest]
    #[case::no_flags("/ready/")]
    #[case::empty_pattern("//m")]
    #[case::path("/usr/bin")]
    #[case::path_ending_in_a_flag("/usr/local/m")]
    #[case::unclosed("/tmp")]
    fn finds_no_flags_on_other_slash_words(#[case] text: &str) {
        assert_eq!(flagged_regex(text), None);
    }

    #[test]
    fn keeps_unquoted_theme_objects_as_written() {
        assert_eq!(
            split(r##"Set Theme {"background": "#141432"} # dark"##),
            ["Set", "Theme", r##"{"background": "#141432"}"##]
        );
        assert_eq!(split(r#"Type {"a": 1}"#), ["Type", "{a:", "1}"]);
    }

    #[test]
    fn splits_commands_from_strings_without_a_space() {
        assert_eq!(split(r#"Type"a b" Enter"#), ["Type", "a b", "Enter"]);
        assert_eq!(split("Type@100ms'a b'"), ["Type@100ms", "a b"]);
        assert_eq!(split(r#"En"ter" "Type"x"#), ["Enter", "Typex"]);
    }

    #[test]
    fn keeps_backtick_strings_as_written() {
        let line = format!("Type `{SPECIAL_CHARACTERS}` Enter");
        assert_eq!(split(&line), ["Type", SPECIAL_CHARACTERS, "Enter"]);
    }

    #[test]
    fn reads_an_empty_backtick_string() {
        assert_eq!(split("Caption `` Enter"), ["Caption", "", "Enter"]);
    }

    #[test]
    fn splits_a_command_from_a_backtick_string_without_a_space() {
        assert_eq!(split("Type`a b` Enter"), ["Type", "a b", "Enter"]);
    }

    #[test]
    fn splits_a_backtick_string_from_a_command_without_a_space() {
        assert_eq!(split("Type `a b`Enter"), ["Type", "a b", "Enter"]);
    }

    #[rstest]
    #[case::alone("`")]
    #[case::inside_a_word("a`b`c")]
    #[case::key_chord("Ctrl+`")]
    fn keeps_other_backticks(#[case] word: &str) {
        assert_eq!(split(word), [word]);
    }

    #[test]
    fn keeps_backticks_inside_single_quotes() {
        assert_eq!(split("Type 'echo `date`'"), ["Type", "echo `date`"]);
    }

    #[test]
    fn keeps_backticks_inside_double_quotes() {
        assert_eq!(split(r#"Type "echo `date`""#), ["Type", "echo `date`"]);
    }

    #[test]
    fn marks_quoted_and_escaped_words() {
        let quoted: Vec<_> = split_line(r#"Wait "Enter" 'q' \x En"ter" Enter Wait /a b/"#)
            .unwrap()
            .into_iter()
            .map(|token| token.quoted)
            .collect();
        assert_eq!(quoted, [false, true, true, true, true, false, false, false]);
    }

    #[rstest]
    #[case::double_quote(r#"Type "open"#)]
    #[case::single_quote("Type 'open")]
    #[case::backtick("Type `open")]
    #[case::code_fence("Type ```rust")]
    #[case::escaped_closing_quote(r#"Type "a\"#)]
    fn reports_unclosed_quotes(#[case] line: &str) {
        let error = split_line(line).unwrap_err();
        assert_eq!(error.to_string(), "missing closing quote");
    }
}
