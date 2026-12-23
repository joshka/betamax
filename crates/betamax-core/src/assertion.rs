//! Conditions on the screen cells and state of a frame.

use std::ops::Range;

use miette::{miette, Context, IntoDiagnostic};

use crate::ghostty::{StateStyle, TerminalCell, TerminalState};
use crate::runner::TerminalSession;
use crate::state_diff::StateDiff;
use crate::tape::Assertion;
use crate::{DiagnosticCode, Error, Result};

pub(crate) fn check(terminal: &mut impl TerminalSession, assertion: &Assertion) -> Result<()> {
    Prepared::new(assertion)?.check(terminal)
}

/// An assertion with its baseline loaded and validated, so checking it on each frame repeats only
/// the comparison. A missing or invalid baseline fails here, once, instead of on every frame.
pub(crate) struct Prepared<'a> {
    assertion: &'a Assertion,
    baseline: Option<TerminalState>,
}

impl<'a> Prepared<'a> {
    pub(crate) fn new(assertion: &'a Assertion) -> Result<Self> {
        let baseline = match assertion {
            Assertion::State(path) => Some(load_baseline(path)?),
            _ => None,
        };
        Ok(Self {
            assertion,
            baseline,
        })
    }

    pub(crate) fn check(&self, terminal: &mut impl TerminalSession) -> Result<()> {
        check_prepared(terminal, self.assertion, self.baseline.as_ref())
    }
}

fn load_baseline(path: &std::path::Path) -> Result<TerminalState> {
    let unreadable = |report| Error::from(report).with_code(DiagnosticCode::BaselineUnreadable);
    let source = std::fs::read(path)
        .into_diagnostic()
        .wrap_err_with(|| format!("failed to read baseline {}", path.display()))
        .map_err(unreadable)?;
    let expected: TerminalState = serde_json::from_slice(&source)
        .into_diagnostic()
        .wrap_err_with(|| format!("invalid baseline {}", path.display()))
        .map_err(unreadable)?;
    validate_style_indexes(&expected)?;
    Ok(expected)
}

fn check_prepared(
    terminal: &mut impl TerminalSession,
    assertion: &Assertion,
    baseline: Option<&TerminalState>,
) -> Result<()> {
    match assertion {
        Assertion::Text(text) => {
            if text.is_empty() {
                return Err(Error::new(
                    DiagnosticCode::InvalidArgument,
                    "AssertText requires nonempty text".to_string(),
                ));
            }
            let actual = terminal.screen_text()?;
            if !actual.contains(text) {
                return Err(Error::new(
                    DiagnosticCode::TextNotFound,
                    format!("expected visible text {text:?}; actual screen:\n{actual}"),
                ));
            }
        }
        Assertion::Absent { text, .. } => check_absent(terminal, text)?,
        Assertion::Cells { column, row, text } => {
            let cells = terminal.viewport_cells()?;
            let actual = cell_range(&cells, *column, *row, text.len())?;
            for (offset, (cell, expected)) in actual.iter().zip(text).enumerate() {
                if cell.text != *expected {
                    return Err(Error::new(
                        DiagnosticCode::CellsMismatch,
                        format!(
                            "cell ({}, {row}): expected text {expected:?}, actual {:?}",
                            usize::from(*column) + offset,
                            cell.text
                        ),
                    ));
                }
            }
        }
        Assertion::Style {
            column,
            row,
            width,
            expected,
        } => {
            let cells = terminal.viewport_cells()?;
            let actual = cell_range(&cells, *column, *row, usize::from(*width))?;
            for (offset, cell) in actual.iter().enumerate() {
                if !style_matches(expected, &cell.style) {
                    return Err(Error::new(
                        DiagnosticCode::CellsMismatch,
                        format!(
                        "cell ({}, {row}): expected style {expected:?}, actual {:?} on text {:?}",
                        usize::from(*column) + offset,
                        cell.style,
                        cell.text
                    ),
                    ));
                }
            }
        }
        Assertion::State(path) => {
            let expected =
                baseline.ok_or_else(|| miette!("baseline {} not loaded", path.display()))?;
            let actual = terminal.terminal_state()?;
            let diff = StateDiff::between(expected, &actual);
            if !diff.is_empty() {
                return Err(Error::new(
                    DiagnosticCode::BaselineMismatch,
                    format!("baseline {} failed:\n{diff}", path.display()),
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn check_absent(terminal: &mut impl TerminalSession, text: &str) -> Result<()> {
    let actual = terminal.screen_text()?;
    if actual.contains(text) {
        return Err(Error::new(
            DiagnosticCode::TextNotAbsent,
            format!("expected visible text {text:?} to be absent; actual screen:\n{actual}"),
        ));
    }
    Ok(())
}

fn cell_range(
    cells: &[Vec<TerminalCell>],
    column: u16,
    row: u16,
    width: usize,
) -> Result<&[TerminalCell]> {
    if width == 0 {
        return Err(Error::new(
            DiagnosticCode::InvalidArgument,
            "cell assertion range must contain at least one cell".to_string(),
        ));
    }
    let range = Range {
        start: usize::from(column),
        end: usize::from(column).saturating_add(width),
    };
    cells.get(usize::from(row)).and_then(|row| row.get(range)).ok_or_else(|| Error::new(DiagnosticCode::OutsideGrid, format!("assertion range ({column}, {row}) width {width} is outside the visible terminal grid")))
}

fn style_matches(expected: &StateStyle, actual: &StateStyle) -> bool {
    let mut expected = expected.clone();
    expected.fg = expected
        .fg
        .or_else(|| actual.fg.clone())
        .map(|color| color.to_ascii_lowercase());
    expected.bg = expected
        .bg
        .or_else(|| actual.bg.clone())
        .map(|color| color.to_ascii_lowercase());
    if expected.underline.is_empty() {
        expected.underline = "none".into();
    }
    expected == *actual
}

fn validate_style_indexes(state: &TerminalState) -> Result<()> {
    for span in state.viewport.iter().chain(&state.scrollback).flatten() {
        if let crate::ghostty::StateSpan::Styled(_, index) = span {
            if *index >= state.styles.len() {
                return Err(Error::new(
                    DiagnosticCode::BaselineUnreadable,
                    format!(
                        "baseline style index {index} exceeds style table length {}",
                        state.styles.len()
                    ),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_colors_allow_any_color_but_attributes_match_exactly() {
        let actual = StateStyle {
            fg: Some("#abcdef".into()),
            bg: Some("#123456".into()),
            bold: true,
            underline: "none".into(),
            ..StateStyle::default()
        };
        assert!(style_matches(
            &StateStyle {
                bold: true,
                ..StateStyle::default()
            },
            &actual
        ));
        assert!(!style_matches(&StateStyle::default(), &actual));
        assert!(!style_matches(
            &StateStyle {
                fg: Some("#ffffff".into()),
                bold: true,
                ..StateStyle::default()
            },
            &actual
        ));
    }
}
