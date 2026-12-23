//! Defaults for the environment a tape's shell inherits from the process running Betamax.
//!
//! What Betamax inherits depends on where it runs: a terminal, CI, SSH, or a coding agent. These
//! defaults keep the same tape looking the same in each of them.

use portable_pty::CommandBuilder;

/// Locale variables that select the character encoding, highest precedence first.
const ENCODING_VARIABLES: [&str; 3] = ["LC_ALL", "LC_CTYPE", "LANG"];

/// Locale used when none is set: UTF-8 text, with no language or regional formats.
const DEFAULT_LOCALE: &str = "C.UTF-8";

/// Set a UTF-8 locale when the inherited environment selects none.
///
/// Without a locale, programs assume ASCII: bash drops accented letters a tape types, and `less`
/// calls UTF-8 files binary. POSIX treats an empty locale variable as unset, so this does too. Any
/// other value is a choice, including `C`, and is left alone.
pub(crate) fn default_locale(command: &mut CommandBuilder) {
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
