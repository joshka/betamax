//! Wait command matching.
//!
//! Text waits are expressed in tape terms (`Line` or `Screen`, contains or regex). This module
//! converts those terms into terminal-state text and match results while keeping the runner's wait
//! loop focused on timing and frame capture.

use regex::Regex;

use crate::runner::TerminalSession;
use crate::tape::{WaitPattern, WaitTarget};
use crate::{DiagnosticCode, Error, Result};

/// Return the terminal text inspected by a wait command.
///
/// `Screen` uses the full visible viewport text. `Line` uses the row containing the cursor, which
/// matches the usual "wait for prompt" behavior without requiring a tape to know the full screen.
pub(crate) fn wait_target_text(
    terminal: &mut impl TerminalSession,
    target: WaitTarget,
) -> Result<String> {
    match target {
        // The runner waits for prompts without text; see `PtySession::wait_for_prompt`.
        WaitTarget::Prompt | WaitTarget::Screen => terminal.screen_text(),
        WaitTarget::Line => {
            let state = terminal.terminal_state()?;
            Ok(state
                .viewport_text
                .lines()
                .nth(usize::from(state.cursor.y))
                .unwrap_or_default()
                .to_string())
        }
    }
}

/// A wait pattern prepared for repeated matching.
///
/// A wait checks the screen after every burst of output; compiling its regex once keeps that check
/// cheap when a program streams megabytes of image data.
pub(crate) enum WaitMatcher<'a> {
    /// Plain substring search.
    Contains(&'a str),
    /// Compiled regex.
    Regex(Regex),
}

impl<'a> WaitMatcher<'a> {
    /// Prepare `pattern`, reporting an invalid regex before any output is read.
    pub(crate) fn new(pattern: &'a WaitPattern) -> Result<Self> {
        Ok(match pattern {
            WaitPattern::Contains(pattern) => Self::Contains(pattern),
            WaitPattern::Regex(pattern) => Self::Regex(Regex::new(pattern).map_err(|error| {
                Error::new(
                    DiagnosticCode::InvalidRegex,
                    format!("invalid wait regex `{pattern}`: {error}"),
                )
            })?),
        })
    }

    /// Whether `text` satisfies the pattern.
    ///
    /// Screen rows are padded with spaces to the terminal width. A regex may match either the
    /// padded rows or the rows without trailing blanks, so `(?m)^ready$` finds a row that shows
    /// only `ready`, as in VHS, and `Name: ` still finds a prompt whose trailing space is blank.
    /// Plain text needs only the padded rows: it cannot anchor to the end of a row.
    pub(crate) fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Contains(pattern) => text.contains(pattern),
            Self::Regex(regex) => regex.is_match(text) || regex.is_match(&trim_rows(text)),
        }
    }
}

/// Remove trailing blanks from each row and the newline after the last row, keeping blank rows.
///
/// This is the text VHS matches for `Wait+Screen`.
fn trim_rows(text: &str) -> String {
    let mut trimmed = String::with_capacity(text.len());
    for (index, row) in text.lines().enumerate() {
        if index > 0 {
            trimmed.push('\n');
        }
        trimmed.push_str(row.trim_end());
    }
    trimmed
}

/// Human-readable name for wait timeout errors.
pub(crate) fn wait_target_name(target: WaitTarget) -> &'static str {
    match target {
        WaitTarget::Line => "current line",
        WaitTarget::Screen => "screen",
        WaitTarget::Prompt => "prompt",
    }
}

/// Human-readable pattern description for wait timeout errors.
pub(crate) fn wait_pattern_name(pattern: &WaitPattern) -> String {
    match pattern {
        WaitPattern::Contains(pattern) => format!("text `{pattern}`"),
        WaitPattern::Regex(pattern) => format!("regex /{pattern}/"),
    }
}

/// Accept either raw regex text or a slash-delimited regex string.
///
/// `Set WaitPattern "/>$/"` and `Set WaitPattern ">$"` therefore mean the same thing, which makes
/// default configuration less surprising than requiring one specific spelling.
pub(crate) fn regex_source(pattern: &str) -> String {
    if pattern.len() >= 2 && pattern.starts_with('/') && pattern.ends_with('/') {
        pattern[1..pattern.len() - 1].to_string()
    } else {
        pattern.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_patterns_match_text_or_regex() {
        let matches = |pattern| WaitMatcher::new(&pattern).unwrap().is_match("api ok");
        assert!(matches(WaitPattern::Contains("ok".to_string())));
        assert!(matches(WaitPattern::Regex("a.*ok".to_string())));
        assert!(!matches(WaitPattern::Contains("no".to_string())));
    }

    fn regex_matches(pattern: &str, screen: &str) -> bool {
        let pattern = WaitPattern::Regex(pattern.to_string());
        WaitMatcher::new(&pattern).unwrap().is_match(screen)
    }

    #[test]
    fn row_end_anchor_ignores_padding() {
        let screen = "$ run     \nready     \n          \n";
        assert!(regex_matches("(?m)^ready$", screen));
        assert!(regex_matches(r"run\nready\n", screen));
        assert!(!regex_matches("(?m)^read$", screen));
        // Without multi-line mode, `$` is still the end of the screen, not of a row.
        assert!(!regex_matches("ready$", screen));
        assert!(regex_matches("ready$", "$ run     \nready     \n"));
    }

    #[test]
    fn regexes_can_still_match_padding() {
        let screen = "Name:     \n>         \nready     \n";
        for pattern in ["Name: ", "(?m)^ready +$", "(?m)^ready *$"] {
            assert!(regex_matches(pattern, screen), "{pattern}");
        }
    }

    #[test]
    fn plain_text_can_still_match_padding() {
        let pattern = WaitPattern::Contains("Name: ".to_string());
        let matcher = WaitMatcher::new(&pattern).unwrap();
        assert!(matcher.is_match("Name:     \n"));
    }

    #[test]
    fn invalid_wait_regexes_fail_before_matching() {
        let pattern = WaitPattern::Regex("(".to_string());
        assert!(WaitMatcher::new(&pattern).is_err());
    }

    #[test]
    fn regex_source_accepts_slashes_or_raw_pattern() {
        assert_eq!(regex_source("/>$/"), ">$");
        assert_eq!(regex_source(">$"), ">$");
    }
}
