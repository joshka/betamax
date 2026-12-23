//! Shared CLI warning presentation.

use std::fmt::Display;

use betamax_core::tape::TapeWarning;
use betamax_core::DiagnosticCode;
use supports_hyperlinks::Stream;

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_YELLOW: &str = "\x1b[33m";

/// Print one advisory tape warning to stderr as `warning[<code>]: <tape>: <location>: <message>`.
///
/// The code links to its documentation in terminals that support hyperlinks.
pub(super) fn print_tape_warning(tape: impl Display, warning: &TapeWarning) {
    let code = linked_code(warning.kind.code(), supports_hyperlinks::on(Stream::Stderr));
    eprintln!("{ANSI_YELLOW}warning[{code}]{ANSI_RESET}: {tape}: {warning}");
}

/// The code, wrapped in an OSC 8 hyperlink to its documentation when `link` is set.
fn linked_code(code: DiagnosticCode, link: bool) -> String {
    if link {
        format!("\x1b]8;;{}\x1b\\{code}\x1b]8;;\x1b\\", code.docs_url())
    } else {
        code.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_links_to_its_docs_only_when_supported() {
        let code = DiagnosticCode::LateSetting;
        assert_eq!(linked_code(code, false), "late-setting");
        assert_eq!(
            linked_code(code, true),
            "\x1b]8;;https://www.joshka.net/betamax/reference/diagnostics/#late-setting\x1b\\\
             late-setting\x1b]8;;\x1b\\"
        );
    }
}
