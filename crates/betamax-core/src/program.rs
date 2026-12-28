//! Finding the programs a tape names.

use std::ffi::OsStr;
use std::path::PathBuf;

/// Search `PATH` for a program, as a tape's shell would find it.
///
/// This only checks for a file at the joined path. On Unix, whether it can be executed is left to
/// the eventual spawn. Windows adds the extensions in `PATHEXT`, and the tools that come with Git
/// for Windows, which its bash finds but which are not usually on the Windows `PATH`.
pub(crate) fn find_on_path(program: impl AsRef<OsStr>) -> Option<PathBuf> {
    find_in(program.as_ref(), &std::env::var_os("PATH")?)
}

/// Search the directories in `search_path`, a value for `PATH`. See [`find_on_path`].
#[cfg(not(windows))]
pub(crate) fn find_in(program: &OsStr, search_path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(search_path)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

#[cfg(windows)]
pub(crate) use windows::{find_in, with_extension};

#[cfg(windows)]
mod windows {
    use std::ffi::{OsStr, OsString};
    use std::path::{Path, PathBuf};

    /// Extensions of programs, used when `PATHEXT` is not set.
    const DEFAULT_EXTENSIONS: &str = ".COM;.EXE;.BAT;.CMD";

    /// Search the directories in `search_path`, then Git for Windows.
    pub(crate) fn find_in(program: &OsStr, search_path: &OsStr) -> Option<PathBuf> {
        std::env::split_paths(search_path)
            .filter(|dir| !dir.as_os_str().is_empty() && !starts_wsl(program, dir))
            .find_map(|dir| with_extension(&dir.join(program)))
            .or_else(|| {
                git_dirs(search_path)
                    .into_iter()
                    // `bin` has launchers that set up the environment for bash and sh.
                    .flat_map(|git| [git.join("bin"), git.join("usr").join("bin")])
                    .find_map(|dir| with_extension(&dir.join(program)))
            })
    }

    /// Find the file `path` names, which may leave out its extension.
    ///
    /// A file without a known extension is not a program: npm installs a Unix script `tool` beside
    /// `tool.cmd`.
    pub(crate) fn with_extension(path: &Path) -> Option<PathBuf> {
        let extensions =
            std::env::var_os("PATHEXT").unwrap_or_else(|| OsString::from(DEFAULT_EXTENSIONS));
        let extensions = extensions.to_string_lossy();
        let mut extensions = extensions
            .split(';')
            .filter_map(|extension| extension.strip_prefix('.'));
        let complete = path.extension().is_some_and(|extension| {
            extensions
                .clone()
                .any(|known| extension.eq_ignore_ascii_case(known))
        });
        if complete && path.is_file() {
            return Some(path.to_path_buf());
        }
        extensions.find_map(|extension| {
            // Appended, because `with_extension` would replace the end of a name like `python3.12`.
            let mut candidate = path.as_os_str().to_os_string();
            candidate.push(".");
            candidate.push(extension.to_ascii_lowercase());
            let candidate = PathBuf::from(candidate);
            candidate.is_file().then_some(candidate)
        })
    }

    /// Whether `program` in `dir` is the `bash` that Windows supplies to start WSL.
    ///
    /// It runs a Linux distribution, or only prints an error when none is installed. It would
    /// otherwise win, because System32 comes early in `PATH`.
    fn starts_wsl(program: &OsStr, dir: &Path) -> bool {
        let is_bash = Path::new(program)
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("bash"));
        is_bash
            && dir.components().any(|component| {
                ["System32", "Sysnative", "WindowsApps"]
                    .iter()
                    .any(|name| component.as_os_str().eq_ignore_ascii_case(name))
            })
    }

    /// Directories that may hold Git for Windows.
    fn git_dirs(search_path: &OsStr) -> Vec<PathBuf> {
        // The installer puts `Git\cmd` on `PATH`, wherever Git was installed.
        let mut dirs: Vec<_> = std::env::split_paths(search_path)
            .filter(|dir| {
                dir.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("cmd"))
                    && dir.join("git.exe").is_file()
            })
            .filter_map(|dir| dir.parent().map(Path::to_path_buf))
            .collect();
        for (variable, folder) in [("ProgramFiles", "Git"), ("LOCALAPPDATA", r"Programs\Git")] {
            if let Some(base) = std::env::var_os(variable) {
                dirs.push(PathBuf::from(base).join(folder));
            }
        }
        dirs
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn bash_is_never_the_wsl_launcher() {
            for dir in [
                r"C:\Windows\system32",
                r"C:\Users\me\AppData\Local\Microsoft\WindowsApps",
            ] {
                assert!(starts_wsl(OsStr::new("bash"), Path::new(dir)));
                assert!(!starts_wsl(OsStr::new("cmd"), Path::new(dir)));
            }
            assert!(!starts_wsl(
                OsStr::new("bash.exe"),
                Path::new(r"C:\Program Files\Git\bin")
            ));
        }

        #[test]
        fn programs_are_found_without_their_extension() {
            let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
            for name in ["cmd", "cmd.exe"] {
                let found = find_in(OsStr::new(name), system.as_os_str()).unwrap();
                assert_eq!(found, system.join("cmd.exe"));
            }
        }
    }
}
