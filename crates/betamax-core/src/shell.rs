//! Shell launch normalization and terminal environment defaults.
//!
//! VHS examples commonly assume a clean shell with a simple colored `>` prompt. This module applies
//! that convention without requiring every tape to configure a prompt manually.

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path};

use portable_pty::CommandBuilder;

use crate::environment::InheritedEnvironment;
use crate::{DiagnosticCode, Error, Result};

/// Shell used when a tape has no `Set Shell`.
///
/// This matches VHS, so tape commands behave the same regardless of the host user's `$SHELL`.
pub(crate) const DEFAULT_SHELL: &str = "bash";

/// Invisible marker at the end of a prompt, so `Wait+Prompt` can tell that the shell is ready.
///
/// OSC 133 `B` says input starts here and `D` that no command is running. The pair matters: after
/// `B` alone the terminal takes everything up to the next marker for typed input, including command
/// output, and `clear` then moves rows into scrollback instead of erasing them.
///
/// `PS1` and fish's `printf` expand these escapes themselves; zsh prompts need [`ZSH_PROMPT_MARK`].
macro_rules! prompt_mark {
    () => {
        r"\e]133;B\a\e]133;D\a"
    };
}

/// The prompt marker as raw bytes, in the brackets zsh uses for text that takes no space.
const ZSH_PROMPT_MARK: &str = "%{\x1b]133;B\x07\x1b]133;D\x07%}";

/// Adds the prompt marker to `PS1` before each prompt, unless it is already there.
///
/// Setting `PS1` alone would lose the marker when a tape changes it, with `Env PS1` or by typing.
/// The hook stops exporting itself so programs the tape runs do not see it, and discards stderr so
/// `set -x` does not trace it.
const BASH_PROMPT_COMMAND: &str = concat!(
    r#"{ export -n PROMPT_COMMAND; [[ ${PS1-} == *"133;B"* ]] || PS1+='\["#,
    prompt_mark!(),
    r"\]'; } 2>/dev/null"
);

/// Defines fish's prompt. Current fish sends its own markers, but older versions do not.
const FISH_PROMPT: &str = concat!(
    r#"function fish_prompt; set_color 5B56E0; echo -n "> "; set_color normal; printf '"#,
    prompt_mark!(),
    "'; end"
);

/// Shell family that Betamax knows how to make deterministic for examples.
///
/// The distinction matters because each shell has a different mechanism for disabling startup
/// files and installing a VHS-style prompt. Unknown shells still receive generic terminal color
/// defaults, but Betamax avoids guessing shell-specific prompt syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellKind {
    /// GNU/bash-compatible startup flags and PS1 handling.
    Bash,
    /// Fish startup flags and prompt function handling.
    Fish,
    /// Unknown shell; only generic terminal environment variables are applied.
    Other,
    /// Zsh startup flags and prompt handling.
    Zsh,
}

/// Normalized shell argv plus inferred shell family.
///
/// `Settings` stores the raw tape-provided shell argv. This type is created immediately before
/// spawning the PTY so prompt/environment setup can use the same shell classification as argv
/// normalization.
pub(crate) struct ShellLaunch {
    /// Final argv passed to the PTY command builder.
    pub(crate) argv: Vec<OsString>,
    /// Shell family inferred from `argv[0]`.
    pub(crate) kind: ShellKind,
    /// Whether Betamax chose the arguments, so it knows how the shell starts.
    managed: bool,
}

impl ShellLaunch {
    /// Normalize a user-provided shell argv.
    ///
    /// If the tape provided only a shell binary, Betamax adds flags that suppress user startup
    /// files and history where practical. If the tape provided explicit arguments, they are
    /// preserved exactly because the user has taken control of shell startup behavior.
    ///
    /// A relative program path such as `target/debug/app` becomes `./target/debug/app`. As in a
    /// POSIX shell, a separator means a path rather than a `PATH` lookup, but `portable-pty` only
    /// skips `PATH` for programs that start with `./` or `../`.
    pub(crate) fn from_argv(argv: &[OsString]) -> Self {
        let mut argv = argv.to_vec();
        if argv.is_empty() {
            argv.push(OsString::from(DEFAULT_SHELL));
        }

        let program = Path::new(&argv[0]);
        if has_separator(program)
            && matches!(program.components().next(), Some(Component::Normal(_)))
        {
            argv[0] = Path::new(".").join(program).into_os_string();
        }

        let kind = shell_kind(&argv[0]);
        let managed = argv.len() == 1 && kind != ShellKind::Other;
        if argv.len() != 1 {
            return Self {
                argv,
                kind,
                managed,
            };
        }

        match kind {
            ShellKind::Bash => {
                argv.extend(
                    ["--noprofile", "--norc", "--login", "+o", "history"].map(OsString::from),
                );
            }
            ShellKind::Fish => {
                argv.extend(
                    [
                        "--login",
                        "--no-config",
                        "--private",
                        "-C",
                        "function fish_greeting; end",
                        "-C",
                        FISH_PROMPT,
                    ]
                    .map(OsString::from),
                );
            }
            ShellKind::Zsh => {
                argv.extend(["--histnostore", "--no-rcs"].map(OsString::from));
            }
            ShellKind::Other => {}
        }

        Self {
            argv,
            kind,
            managed,
        }
    }

    /// Whether the shell is sure to report its first prompt.
    ///
    /// Startup files or other arguments of the tape's own can remove the marker, as can a tape
    /// that sets `PROMPT_COMMAND` in bash.
    pub(crate) fn reports_prompt(&self, env: &[(String, String)]) -> bool {
        self.managed
            && !(self.kind == ShellKind::Bash && env.iter().any(|(key, _)| key == "PROMPT_COMMAND"))
    }
}

/// Whether a shell program names a path rather than a command to look up on `PATH`.
fn has_separator(program: &Path) -> bool {
    program.components().count() > 1
}

/// Fail before PTY startup when the shell program can't be found.
///
/// A program containing a path separator must exist as given, relative to the current directory,
/// which is also where the shell starts. A bare name is looked up on `PATH`, using a tape `Env
/// PATH` override when present because that is the `PATH` the spawn sees.
/// Checking here gives a targeted error instead of a vague PTY spawn failure, which matters most
/// for the bash default on hosts without bash.
pub(crate) fn ensure_shell_exists(program: &OsStr, env: &[(String, String)]) -> Result<()> {
    let path = Path::new(program);
    let found = if has_separator(path) {
        path.is_file()
    } else {
        let search_path = env
            .iter()
            .rev()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| OsString::from(value))
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default();
        std::env::split_paths(&search_path).any(|dir| dir.join(program).is_file())
    };
    if found {
        return Ok(());
    }
    let name = program.to_string_lossy();
    if program == DEFAULT_SHELL {
        return Err(Error::new(
            DiagnosticCode::ShellNotFound,
            format!(
                "shell `{name}` not found on PATH; tapes run in bash unless they set a shell, \
             so install bash or add `Set Shell \"sh\"` (or another installed shell) to the tape"
            ),
        ));
    }
    if has_separator(path) && path.is_relative() {
        return Err(Error::new(
            DiagnosticCode::ShellNotFound,
            format!(
                "shell `{name}` not found; the path in `Set Shell` is relative to the directory \
             Betamax runs in, not the tape file"
            ),
        ));
    }
    if path.is_file() {
        return Err(Error::new(
            DiagnosticCode::ShellNotFound,
            format!(
                "shell `{name}` not found on PATH; to run the file in the current directory, use \
             `Set Shell \"./{name}\"`"
            ),
        ));
    }
    Err(Error::new(
        DiagnosticCode::ShellNotFound,
        format!("shell `{name}` not found; check the tape's `Set Shell` value"),
    ))
}

/// Infer a supported shell family from the executable name.
fn shell_kind(shell: &OsString) -> ShellKind {
    let name = Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    match name {
        "bash" => ShellKind::Bash,
        "fish" => ShellKind::Fish,
        "zsh" => ShellKind::Zsh,
        _ => ShellKind::Other,
    }
}

/// Apply terminal defaults and tape environment variables to the spawned command.
///
/// Betamax defaults to truecolor terminal behavior and removes `NO_COLOR` so examples render with
/// color by default. `inherited` decides what else happens to variables from Betamax's own
/// environment. Tape-provided `Env` entries are applied last, so a tape can deliberately opt back
/// into `NO_COLOR`, override `TERM`, or replace the prompt environment. Prompts for bash and zsh
/// also get an invisible marker that `Wait+Prompt` waits for.
///
/// Returns the names of inherited variables the shell does not get, excluding any the tape sets.
pub(crate) fn apply_terminal_environment(
    command: &mut CommandBuilder,
    shell: ShellKind,
    inherited: InheritedEnvironment,
    env: &[(String, String)],
) -> Vec<&'static str> {
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env_remove("NO_COLOR");
    command.env("BASH_SILENCE_DEPRECATION_WARNING", "1");
    let mut removed = inherited.apply(command);

    match shell {
        ShellKind::Bash | ShellKind::Other => {
            command.env("PS1", r"\[\e[38;2;90;86;224m\]> \[\e[0m\]");
        }
        ShellKind::Fish => {}
        ShellKind::Zsh => {
            command.env("PROMPT", "%F{#5B56E0}> %f");
            command.env("RPROMPT", "");
            command.env("RPS1", "");
        }
    }

    if shell == ShellKind::Bash {
        command.env("PROMPT_COMMAND", BASH_PROMPT_COMMAND);
    }

    for (key, value) in env {
        command.env(key, value);
    }
    if shell == ShellKind::Zsh {
        // zsh treats PS1 as another name for PROMPT, so a tape may set either.
        for name in ["PROMPT", "PS1"] {
            if let Some(prompt) = command.get_env(name) {
                let mut prompt = prompt.to_os_string();
                prompt.push(ZSH_PROMPT_MARK);
                command.env(name, prompt);
            }
        }
    }
    removed.retain(|name| command.get_env(name).is_none());
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_argv_defaults_to_clean_bash() {
        let launch = ShellLaunch::from_argv(&[]);

        assert_eq!(launch.kind, ShellKind::Bash);
        assert_eq!(
            launch.argv,
            ["bash", "--noprofile", "--norc", "--login", "+o", "history"].map(OsString::from)
        );
    }

    #[test]
    fn missing_default_shell_suggests_set_shell() {
        let env = [("PATH".to_string(), "/nonexistent-betamax-dir".to_string())];

        let error = ensure_shell_exists(OsStr::new("bash"), &env).unwrap_err();

        let message = error.to_string();
        assert!(
            message.contains("shell `bash` not found on PATH"),
            "{message}"
        );
        assert!(message.contains("Set Shell"), "{message}");
    }

    #[test]
    fn missing_shell_path_is_an_error() {
        let error = ensure_shell_exists(OsStr::new("/nonexistent/zsh"), &[]).unwrap_err();

        assert!(error
            .to_string()
            .contains("shell `/nonexistent/zsh` not found"));
    }

    #[test]
    fn missing_relative_shell_path_names_its_base() {
        let error = ensure_shell_exists(OsStr::new("./nonexistent/app"), &[]).unwrap_err();

        let message = error.to_string();
        assert!(message.contains("`./nonexistent/app`"), "{message}");
        assert!(
            message.contains("relative to the directory Betamax runs in"),
            "{message}"
        );
    }

    #[test]
    fn bare_name_in_current_directory_suggests_a_path() {
        // Cargo runs unit tests from the package root, which has a Cargo.toml.
        let error = ensure_shell_exists(OsStr::new("Cargo.toml"), &[]).unwrap_err();

        let message = error.to_string();
        assert!(message.contains("not found on PATH"), "{message}");
        assert!(message.contains(r#"Set Shell "./Cargo.toml""#), "{message}");
    }

    #[test]
    #[cfg_attr(windows, ignore = "Unix shell lookup")]
    fn only_relative_paths_gain_a_dot_prefix() {
        for (program, expected) in [
            ("target/debug/app", "./target/debug/app"),
            ("./app", "./app"),
            ("../app", "../app"),
            ("/usr/bin/app", "/usr/bin/app"),
            ("app", "app"),
        ] {
            let launch = ShellLaunch::from_argv(&[OsString::from(program)]);
            assert_eq!(launch.argv, [OsString::from(expected)]);
        }

        let launch = ShellLaunch::from_argv(&["bin/app", "sub/file"].map(OsString::from));
        assert_eq!(launch.argv, ["./bin/app", "sub/file"].map(OsString::from));
    }

    #[test]
    #[cfg_attr(windows, ignore = "Unix shell lookup")]
    fn shell_lookup_uses_tape_path() {
        let dir = std::env::temp_dir();
        let env = [("PATH".to_string(), "/nonexistent-betamax-dir".to_string())];
        assert!(ensure_shell_exists(OsStr::new("sh"), &env).is_err());

        let env = [(
            "PATH".to_string(),
            format!("/nonexistent-betamax-dir:/bin:{}", dir.display()),
        )];
        ensure_shell_exists(OsStr::new("sh"), &env).unwrap();
    }

    #[test]
    fn terminal_environment_defaults_to_color() {
        let mut command = CommandBuilder::new("sh");
        command.env("NO_COLOR", "1");

        apply_terminal_environment(
            &mut command,
            ShellKind::Bash,
            InheritedEnvironment::Default,
            &[],
        );

        assert_eq!(
            command.get_env("TERM").and_then(|value| value.to_str()),
            Some("xterm-256color")
        );
        assert_eq!(
            command
                .get_env("COLORTERM")
                .and_then(|value| value.to_str()),
            Some("truecolor")
        );
        assert!(command.get_env("NO_COLOR").is_none());
        assert_eq!(
            command.get_env("PS1").and_then(|value| value.to_str()),
            Some(r"\[\e[38;2;90;86;224m\]> \[\e[0m\]")
        );
        assert_eq!(
            command
                .get_env("BASH_SILENCE_DEPRECATION_WARNING")
                .and_then(|value| value.to_str()),
            Some("1")
        );
    }

    #[test]
    fn tape_environment_overrides_color_defaults() {
        let mut command = CommandBuilder::new("sh");
        let env = vec![
            ("TERM".to_string(), "dumb".to_string()),
            ("NO_COLOR".to_string(), "1".to_string()),
        ];

        apply_terminal_environment(
            &mut command,
            ShellKind::Bash,
            InheritedEnvironment::Default,
            &env,
        );

        assert_eq!(
            command.get_env("TERM").and_then(|value| value.to_str()),
            Some("dumb")
        );
        assert_eq!(
            command.get_env("NO_COLOR").and_then(|value| value.to_str()),
            Some("1")
        );
    }

    #[test]
    fn tape_environment_restores_a_removed_variable() {
        let mut command = CommandBuilder::new("sh");
        command.env("CI", "true");
        command.env("FORCE_COLOR", "0");
        let env = [("CI".to_string(), "1".to_string())];

        let removed = apply_terminal_environment(
            &mut command,
            ShellKind::Bash,
            InheritedEnvironment::Default,
            &env,
        );

        assert!(!removed.contains(&"CI"));
        assert!(removed.contains(&"FORCE_COLOR"));
        assert_eq!(command.get_env("CI").unwrap(), "1");
    }

    #[test]
    fn expands_known_shells_to_vhs_style_launches() {
        let launch = ShellLaunch::from_argv(&[OsString::from("bash")]);

        assert_eq!(launch.kind, ShellKind::Bash);
        assert_eq!(
            launch.argv,
            ["bash", "--noprofile", "--norc", "--login", "+o", "history"].map(OsString::from)
        );

        let launch = ShellLaunch::from_argv(&[OsString::from("/bin/zsh")]);

        assert_eq!(launch.kind, ShellKind::Zsh);
        assert_eq!(
            launch.argv,
            ["/bin/zsh", "--histnostore", "--no-rcs"].map(OsString::from)
        );
    }

    #[test]
    fn only_shells_set_up_by_betamax_are_sure_to_report_a_prompt() {
        let reports = |argv: &[&str], env: &[(String, String)]| {
            let argv: Vec<_> = argv.iter().map(OsString::from).collect();
            ShellLaunch::from_argv(&argv).reports_prompt(env)
        };
        let hook = [("PROMPT_COMMAND".to_string(), "date".to_string())];

        assert!(reports(&[], &[]));
        assert!(reports(&["fish"], &[]));
        assert!(reports(&["zsh"], &hook));
        assert!(!reports(&["bash"], &hook));
        assert!(!reports(&["bash", "-i"], &[]));
        assert!(!reports(&["sh"], &[]));
    }

    #[test]
    fn leaves_explicit_shell_arguments_untouched() {
        let launch = ShellLaunch::from_argv(&[
            OsString::from("bash"),
            OsString::from("--noprofile"),
            OsString::from("-i"),
        ]);

        assert_eq!(launch.kind, ShellKind::Bash);
        assert_eq!(
            launch.argv,
            ["bash", "--noprofile", "-i"].map(OsString::from)
        );
    }
}
