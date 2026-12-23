//! Defaults for the environment a tape's shell inherits from the process running Betamax.
//!
//! What Betamax inherits depends on where it runs: a terminal, CI, SSH, or a coding agent. These
//! defaults keep the same tape looking the same in each of them.

use portable_pty::CommandBuilder;

use crate::{DiagnosticCode, Error, Result};

/// Variables that tell programs who started them rather than what the terminal can do.
///
/// Programs react by dropping color, skipping prompts, or shortening output, so a recording would
/// not show what a person sees. Names are exact: a prefix such as `CLAUDE_CODE_` would also match
/// the credentials and settings needed to record that program. `CLICOLOR` is not listed because
/// macOS `ls` needs it for color.
const REMOVED_VARIABLES: [&str; 15] = [
    // CI systems
    "CI",
    "CONTINUOUS_INTEGRATION",
    "GITHUB_ACTIONS",
    // Color overrides, which take precedence over the terminal's own capabilities
    "FORCE_COLOR",
    // Coding agents
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ID",
    "CODEX_CI",
    "CODEX_SESSION_ID",
    "CODEX_THREAD_ID",
    "CODEX_TOOL_CALL_ID",
];

/// Locale variables that select the character encoding, highest precedence first.
const ENCODING_VARIABLES: [&str; 3] = ["LC_ALL", "LC_CTYPE", "LANG"];

/// Locale used when none is set: UTF-8 text, with no language or regional formats.
const DEFAULT_LOCALE: &str = "C.UTF-8";

/// How a tape treats the environment Betamax runs in, from `Set Environment`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InheritedEnvironment {
    /// Remove [`REMOVED_VARIABLES`] and supply a locale when none is set.
    #[default]
    Default,
    /// Pass everything through.
    Inherit,
}

impl InheritedEnvironment {
    /// Parse the value of `Set Environment`.
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value.to_ascii_lowercase().as_str() {
            "default" => Ok(Self::Default),
            "inherit" => Ok(Self::Inherit),
            _ => Err(Error::new(
                DiagnosticCode::InvalidSetting,
                format!("Set Environment expects Default or Inherit, got `{value}`"),
            )),
        }
    }

    /// Adjust the environment `command` inherited and return the names of removed variables.
    pub(crate) fn apply(self, command: &mut CommandBuilder) -> Vec<&'static str> {
        if self == Self::Inherit {
            return Vec::new();
        }
        default_locale(command);
        let removed: Vec<_> = REMOVED_VARIABLES
            .into_iter()
            .filter(|name| command.get_env(name).is_some())
            .collect();
        for name in &removed {
            command.env_remove(name);
        }
        removed
    }
}

/// Set a UTF-8 locale when the inherited environment selects none.
///
/// Without a locale, programs assume ASCII: bash drops accented letters a tape types, and `less`
/// calls UTF-8 files binary. POSIX treats an empty locale variable as unset, so this does too. Any
/// other value is a choice, including `C`, and is left alone.
fn default_locale(command: &mut CommandBuilder) {
    let has_locale = ENCODING_VARIABLES
        .iter()
        .any(|name| command.get_env(name).is_some_and(|value| !value.is_empty()));
    if !has_locale {
        command.env("LANG", DEFAULT_LOCALE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `LANG` a shell gets when the inherited locale variables are exactly `inherited`.
    fn lang_after_default(inherited: &[(&str, &str)]) -> Option<String> {
        let mut command = CommandBuilder::new("sh");
        command.env_clear();
        for (name, value) in inherited {
            command.env(name, value);
        }
        default_locale(&mut command);
        command
            .get_env("LANG")
            .map(|value| value.to_str().unwrap().to_string())
    }

    #[test]
    fn default_removes_markers_and_keeps_everything_else() {
        let mut command = CommandBuilder::new("sh");
        command.env_clear();
        for name in ["CI", "FORCE_COLOR", "CLAUDECODE"] {
            command.env(name, "");
        }
        for name in ["PATH", "HOME", "CLICOLOR", "CLAUDE_CODE_OAUTH_TOKEN"] {
            command.env(name, "kept");
        }

        let removed = InheritedEnvironment::Default.apply(&mut command);

        // An empty value still counts: many programs only check that the variable exists.
        assert_eq!(removed, ["CI", "FORCE_COLOR", "CLAUDECODE"]);
        assert!(command.get_env("CI").is_none());
        for name in ["PATH", "HOME", "CLICOLOR", "CLAUDE_CODE_OAUTH_TOKEN"] {
            assert_eq!(command.get_env(name).unwrap(), "kept", "{name}");
        }
    }

    #[test]
    fn inherit_changes_nothing() {
        let mut command = CommandBuilder::new("sh");
        command.env_clear();
        command.env("CI", "true");

        assert!(InheritedEnvironment::Inherit.apply(&mut command).is_empty());

        assert_eq!(command.get_env("CI").unwrap(), "true");
        assert!(command.get_env("LANG").is_none());
    }

    #[test]
    fn missing_or_empty_locale_becomes_utf8() {
        for inherited in [&[][..], &[("LANG", "")], &[("LC_ALL", ""), ("LANG", "")]] {
            assert_eq!(
                lang_after_default(inherited).as_deref(),
                Some("C.UTF-8"),
                "{inherited:?}"
            );
        }
    }

    #[test]
    fn chosen_locale_is_kept() {
        for (inherited, lang) in [
            (("LANG", "C"), Some("C")),
            (("LANG", "de_DE.ISO8859-1"), Some("de_DE.ISO8859-1")),
            (("LC_ALL", "C"), None),
            (("LC_CTYPE", "UTF-8"), None),
        ] {
            assert_eq!(
                lang_after_default(&[inherited]).as_deref(),
                lang,
                "{inherited:?}"
            );
        }
    }
}
