//! Shell launch normalization and terminal environment defaults.
//!
//! VHS examples commonly assume a clean shell with a simple colored `>` prompt. This module applies
//! that convention without requiring every tape to configure a prompt manually.

use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use portable_pty::CommandBuilder;

use crate::environment::InheritedEnvironment;
use crate::program::find_in;
use crate::{DiagnosticCode, Error, Result};

/// Shell used when a tape has no `Set Shell`.
///
/// This matches VHS, which uses `cmd` on Windows because every system has it. It is the same
/// whatever the host user's `$SHELL` is.
pub(crate) const DEFAULT_SHELL: &str = if cfg!(windows) { "cmd" } else { "bash" };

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

/// Sets up PowerShell: no saved history or suggestions, and the prompt.
///
/// Windows PowerShell comes with a PSReadLine too old to know about suggestions.
///
/// PSReadLine redraws the end of the prompt to show whether the line has a syntax error. It would
/// count the prompt marker as visible text and draw over the prompt, so `-PromptText` says what is
/// there: the same text with and without an error, as most half-typed lines have one.
const POWERSHELL_SETUP: &str = concat!(
    "try { Set-PSReadLineOption -HistorySaveStyle SaveNothing -PredictionSource None } ",
    "catch { Set-PSReadLineOption -HistorySaveStyle SaveNothing }; ",
    r#"& { $p = "$([char]27)[38;2;90;86;224m>$([char]27)[0m "; "#,
    "Set-PSReadLineOption -PromptText $p, $p }; ",
    r#"function prompt { $e = [char]27; $a = [char]7; "#,
    r#""${e}[38;2;90;86;224m>${e}[0m ${e}]133;B${a}${e}]133;D${a}" }"#
);

/// The prompt for `cmd`, where `$E` is an escape character and `$G` is `>`.
const CMD_PROMPT: &str = r"$E[38;2;90;86;224m$G$E[0m $E]133;B$E\$E]133;D$E\";

/// Shell family that Betamax knows how to make deterministic for examples.
///
/// The distinction matters because each shell has a different mechanism for disabling startup
/// files and installing a VHS-style prompt. Unknown shells still receive generic terminal color
/// defaults, but Betamax avoids guessing shell-specific prompt syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellKind {
    /// GNU/bash-compatible startup flags and PS1 handling.
    Bash,
    /// Command Prompt on Windows, set up through `PROMPT`.
    Cmd,
    /// Fish startup flags and prompt function handling.
    Fish,
    /// Unknown shell; only generic terminal environment variables are applied.
    Other,
    /// PowerShell or Windows PowerShell startup flags and prompt function handling.
    PowerShell,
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
            ShellKind::Cmd => {
                // `/D` skips startup commands from the registry. `/K` with a command that does
                // nothing leaves out the version banner.
                argv.extend(["/D", "/K", "rem"].map(OsString::from));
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
            ShellKind::PowerShell => {
                argv.extend(
                    [
                        "-NoLogo",
                        "-NoProfile",
                        "-NoExit",
                        "-Command",
                        POWERSHELL_SETUP,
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
    /// that sets `PROMPT_COMMAND` in bash or `PROMPT` in `cmd`.
    pub(crate) fn reports_prompt(&self, env: &[(String, String)]) -> bool {
        let replaced_by = match self.kind {
            ShellKind::Bash => "PROMPT_COMMAND",
            ShellKind::Cmd => "PROMPT",
            _ => return self.managed,
        };
        self.managed && !env.iter().any(|(key, _)| is_variable(key, replaced_by))
    }
}

/// Whether `key` names the environment variable `name`. Windows ignores case in names.
fn is_variable(key: &str, name: &str) -> bool {
    if cfg!(windows) {
        key.eq_ignore_ascii_case(name)
    } else {
        key == name
    }
}

/// Split a `Set Shell` value into a program and its arguments, as a POSIX shell would.
///
/// With `windows_paths`, a backslash is an ordinary character unless it is before a quote, a space
/// or another backslash, so `C:\\tools\\app.exe` can be written as it is.
pub(crate) fn split_command(
    command: &str,
    windows_paths: bool,
) -> std::result::Result<Vec<String>, shell_words::ParseError> {
    if !windows_paths {
        return shell_words::split(command);
    }
    let mut posix = String::with_capacity(command.len());
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        posix.push(ch);
        match ch {
            '\\' if quote != Some('\'') => match chars.peek() {
                Some('\\' | '"' | '\'' | ' ') => posix.extend(chars.next()),
                _ => posix.push('\\'),
            },
            '\'' | '"' if quote == Some(ch) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            _ => {}
        }
    }
    shell_words::split(&posix)
}

/// Whether a shell program names a path rather than a command to look up on `PATH`.
fn has_separator(program: &Path) -> bool {
    program.components().count() > 1
}

/// Find the shell program, failing before PTY startup when there is none.
///
/// Returns the program to start: `program` itself on Unix. On Windows this is the full path,
/// because `portable-pty` would search `PATH` differently there.
///
/// A program containing a path separator must exist as given, relative to the current directory,
/// which is also where the shell starts. A bare name is looked up on `PATH`, using a tape `Env
/// PATH` override when present because that is the `PATH` the spawn sees.
/// Checking here gives a targeted error instead of a vague PTY spawn failure, which matters most
/// for the bash default on hosts without bash.
pub(crate) fn find_shell(program: &OsStr, env: &[(String, String)]) -> Result<OsString> {
    let path = Path::new(program);
    let found = if has_separator(path) {
        find_file(path)
    } else {
        let search_path = env
            .iter()
            .rev()
            .find(|(key, _)| is_variable(key, "PATH"))
            .map(|(_, value)| OsString::from(value))
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default();
        find_in(program, &search_path)
    };
    if let Some(found) = found {
        return Ok(if cfg!(windows) {
            std::path::absolute(&found).unwrap_or(found).into()
        } else {
            program.to_owned()
        });
    }
    let name = program.to_string_lossy();
    if program == "bash" && cfg!(windows) {
        return Err(Error::new(
            DiagnosticCode::ShellNotFound,
            format!(
                "shell `{name}` not found; install Git for Windows, which includes it, or set \
                 another shell, such as `Set Shell \"powershell\"`"
            ),
        ));
    }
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

/// Find the file a program path names.
fn find_file(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    return crate::program::with_extension(path);
    #[cfg(not(windows))]
    path.is_file().then(|| path.to_path_buf())
}

/// Infer a supported shell family from the executable name.
fn shell_kind(shell: &OsString) -> ShellKind {
    let name = Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let windows_name = name.to_ascii_lowercase();
    let name = if cfg!(windows) {
        windows_name.strip_suffix(".exe").unwrap_or(&windows_name)
    } else {
        name
    };
    match name {
        "bash" => ShellKind::Bash,
        "cmd" if cfg!(windows) => ShellKind::Cmd,
        "pwsh" | "powershell" => ShellKind::PowerShell,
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
        ShellKind::Cmd => command.env("PROMPT", CMD_PROMPT),
        ShellKind::Fish | ShellKind::PowerShell => {}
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
    #[cfg(windows)]
    fn empty_argv_defaults_to_clean_cmd() {
        let launch = ShellLaunch::from_argv(&[]);

        assert_eq!(launch.kind, ShellKind::Cmd);
        assert_eq!(launch.argv, ["cmd", "/D", "/K", "rem"].map(OsString::from));
    }

    #[test]
    #[cfg(unix)]
    fn empty_argv_defaults_to_clean_bash() {
        let launch = ShellLaunch::from_argv(&[]);

        assert_eq!(launch.kind, ShellKind::Bash);
        assert_eq!(
            launch.argv,
            ["bash", "--noprofile", "--norc", "--login", "+o", "history"].map(OsString::from)
        );
    }

    #[test]
    #[cfg(unix)]
    fn missing_default_shell_suggests_set_shell() {
        let env = [("PATH".to_string(), "/nonexistent-betamax-dir".to_string())];

        let error = find_shell(OsStr::new("bash"), &env).unwrap_err();

        let message = error.to_string();
        assert!(
            message.contains("shell `bash` not found on PATH"),
            "{message}"
        );
        assert!(message.contains("Set Shell"), "{message}");
    }

    #[test]
    fn missing_shell_path_is_an_error() {
        let error = find_shell(OsStr::new("/nonexistent/zsh"), &[]).unwrap_err();

        assert!(error
            .to_string()
            .contains("shell `/nonexistent/zsh` not found"));
    }

    #[test]
    fn missing_relative_shell_path_names_its_base() {
        let error = find_shell(OsStr::new("./nonexistent/app"), &[]).unwrap_err();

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
        let error = find_shell(OsStr::new("Cargo.toml"), &[]).unwrap_err();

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
        assert!(find_shell(OsStr::new("sh"), &env).is_err());

        let env = [(
            "PATH".to_string(),
            format!("/nonexistent-betamax-dir:/bin:{}", dir.display()),
        )];
        find_shell(OsStr::new("sh"), &env).unwrap();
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
    fn windows_paths_keep_their_backslashes() {
        let split = |command| split_command(command, true).unwrap();
        for path in [
            r"C:\tools\app.exe",
            r"'C:\tools\app.exe'",
            r#""C:\tools\app.exe""#,
        ] {
            assert_eq!(split(path), [r"C:\tools\app.exe"], "{path}");
        }
        assert_eq!(
            split(r#""C:\Program Files\Git\bin\bash.exe" -c 'printf "\e[31m"' \"x\" a\ b"#),
            [
                r"C:\Program Files\Git\bin\bash.exe",
                "-c",
                r#"printf "\e[31m""#,
                r#""x""#,
                "a b"
            ]
        );
        assert_eq!(split_command(r"C:\tools", false).unwrap(), ["C:tools"]);
        assert!(split_command("'open", true).is_err());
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
