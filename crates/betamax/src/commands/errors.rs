//! Errors the CLI reports itself, with the same codes and documentation links as `betamax-core`.

use betamax_core::DiagnosticCode;
use miette::{miette, Report};

/// Build an error that prints `code` and a link to its documentation.
pub(super) fn coded(code: DiagnosticCode, message: impl AsRef<str>) -> Report {
    miette!(
        code = code.as_str(),
        url = code.docs_url(),
        "{}",
        message.as_ref()
    )
}
