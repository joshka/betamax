//! Replacing an output file only once its new contents are complete.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use miette::IntoDiagnostic;

use super::ensure_parent_dir;
use crate::Result;

/// Keeps temporary names unique when one process writes several outputs at once.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A buffered output file that replaces its target when [`commit`](Self::commit) succeeds.
///
/// Contents go to a hidden temporary file beside the target. Dropping this without committing, as
/// an early return on an encoding error does, removes the temporary file and leaves the target as
/// it was.
///
/// The target is written directly when it cannot be replaced by renaming: a device or pipe, a
/// dangling symlink, or a file in a directory that does not accept new files.
pub(crate) struct OutputFile {
    writer: BufWriter<File>,
    /// Path the caller asked for, used in error messages.
    path: PathBuf,
    /// Path to replace: `path` with any symlink followed, so the link itself survives.
    target: PathBuf,
    /// Where the contents are, or `None` when writing the target directly.
    temp: Option<TempFile>,
}

impl OutputFile {
    /// Start replacing `path`, creating its parent directory if needed.
    ///
    /// # Errors
    ///
    /// Returns an error if the parent directory or the file cannot be created, or if an existing
    /// file is not writable.
    pub(crate) fn create(path: &Path) -> Result<Self> {
        ensure_parent_dir(path)?;
        Self::open(path).into_diagnostic().map_err(|error| {
            error
                .wrap_err(format!("failed to create {}", path.display()))
                .into()
        })
    }

    fn open(path: &Path) -> io::Result<Self> {
        let is_link = path.is_symlink();
        let target = if is_link {
            path.canonicalize().ok()
        } else {
            Some(path.to_path_buf())
        };
        if let Some(target) = target {
            let existing = fs::metadata(&target).ok();
            if existing.as_ref().is_none_or(fs::Metadata::is_file) {
                if existing.is_some() {
                    // Renaming would replace a read-only file, so check that it accepts writes.
                    OpenOptions::new().write(true).open(&target)?;
                }
                match TempFile::beside(&target, existing.as_ref()) {
                    Ok((temp, file)) => {
                        return Ok(Self {
                            writer: BufWriter::new(file),
                            path: path.to_path_buf(),
                            target,
                            temp: Some(temp),
                        });
                    }
                    // The directory refuses new files, but the file itself is writable.
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {}
                    // Writing directly after any other error, such as a full disk, would truncate
                    // the target with no room for its replacement.
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(Self {
            writer: BufWriter::new(File::create(path)?),
            path: path.to_path_buf(),
            target: path.to_path_buf(),
            temp: None,
        })
    }

    /// Path the caller asked for.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// File that holds the contents until the commit, for a program that writes by path.
    ///
    /// It has the target's extension, which ffmpeg uses to choose a format.
    pub(crate) fn staging_path(&self) -> &Path {
        self.temp.as_ref().map_or(&self.target, |temp| &temp.0)
    }

    /// Flush the contents and put them in place of the target.
    ///
    /// # Errors
    ///
    /// Returns an error if buffered contents cannot be written or the target cannot be replaced.
    pub(crate) fn commit(self) -> Result<()> {
        let Self {
            mut writer,
            path,
            target,
            temp,
        } = self;
        writer
            .flush()
            .and_then(|()| {
                // Windows does not rename a file that is still open.
                drop(writer);
                let Some(temp) = temp else { return Ok(()) };
                fs::rename(&temp.0, &target).or_else(|error| match error.kind() {
                    // A file mounted on its own, as containers do, or open elsewhere on Windows can
                    // be written but not renamed over.
                    io::ErrorKind::ResourceBusy
                    | io::ErrorKind::CrossesDevices
                    | io::ErrorKind::PermissionDenied => fs::copy(&temp.0, &target).map(|_| ()),
                    _ => Err(error),
                })
            })
            .into_diagnostic()
            .map_err(|error| {
                error
                    .wrap_err(format!("failed to write {}", path.display()))
                    .into()
            })
    }
}

impl Write for OutputFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writer.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

impl Seek for OutputFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.writer.seek(position)
    }
}

/// A temporary file, removed on drop unless it has been renamed away.
struct TempFile(PathBuf);

impl TempFile {
    /// Create a file in `target`'s directory with its extension and any `existing` permissions.
    fn beside(target: &Path, existing: Option<&fs::Metadata>) -> io::Result<(Self, File)> {
        let mut name = format!(
            ".betamax-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        if let Some(extension) = target.extension() {
            name.push('.');
            name.push_str(&extension.to_string_lossy());
        }
        let path = target.with_file_name(name);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let temp = Self(path);
        if let Some(existing) = existing {
            fs::set_permissions(&temp.0, existing.permissions())?;
        }
        Ok((temp, file))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        // Already gone after a successful rename.
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::media::{write_gif, write_webp_animation, Frame, PixelFormat};

    /// An empty directory holding `out.txt` with the text `old`.
    fn directory(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("betamax-output-file-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("out.txt"), "old").unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn target_changes_only_on_commit() {
        let dir = directory("commit");
        let path = dir.join("out.txt");

        let mut abandoned = OutputFile::create(&path).unwrap();
        abandoned.write_all(b"partial").unwrap();
        abandoned.flush().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(abandoned.staging_path().extension().unwrap(), "txt");
        drop(abandoned);
        assert_eq!(names(&dir), ["out.txt"]);

        let mut replaced = OutputFile::create(&path).unwrap();
        replaced.write_all(b"new").unwrap();
        replaced.commit().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names(&dir), ["out.txt"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_animation_keeps_the_old_file() {
        let dir = directory("animation");
        let frame = |stride, width| Frame {
            width,
            height: 1,
            stride,
            pixels: vec![0; 8],
            format: PixelFormat::Rgba8,
        };
        let hold = Duration::from_millis(100);
        // The second frame fails after the file has been started.
        let gif = [(frame(4, 1), hold), (frame(8, 2), hold)];
        let webp = [(frame(4, 1), hold), (frame(1, 1), hold)];
        for (name, result) in [
            ("out.gif", {
                fs::write(dir.join("out.gif"), "old").unwrap();
                write_gif(&dir.join("out.gif"), &gif)
            }),
            ("out.webp", {
                fs::write(dir.join("out.webp"), "old").unwrap();
                write_webp_animation(&dir.join("out.webp"), &webp)
            }),
        ] {
            assert!(result.is_err(), "{name}");
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"old", "{name}");
        }
        assert_eq!(names(&dir), ["out.gif", "out.txt", "out.webp"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_and_permissions_survive_replacement() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let dir = directory("links");
        let path = dir.join("out.txt");
        let link = dir.join("link.txt");
        symlink("out.txt", &link).unwrap();
        symlink("later.txt", dir.join("dangling.txt")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();

        for name in ["link.txt", "dangling.txt"] {
            let mut output = OutputFile::create(&dir.join(name)).unwrap();
            output.write_all(b"new").unwrap();
            output.commit().unwrap();
            assert!(dir.join(name).is_symlink());
        }
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read(dir.join("later.txt")).unwrap(), b"new");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A directory that refuses new files can still hold a writable output.
    #[cfg(unix)]
    #[test]
    fn unwritable_directory_falls_back_to_writing_the_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = directory("locked");
        let path = dir.join("out.txt");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        let mut output = OutputFile::create(&path).unwrap();
        output.write_all(b"new").unwrap();
        output.commit().unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(names(&dir), ["out.txt"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn devices_are_written_directly() {
        let mut output = OutputFile::create(Path::new("/dev/null")).unwrap();
        assert_eq!(output.staging_path(), Path::new("/dev/null"));
        output.write_all(b"discarded").unwrap();
        output.commit().unwrap();
    }

    /// Small contents reach the disk only on the last flush, whose error must not be lost.
    #[cfg(target_os = "linux")]
    #[test]
    fn full_disk_is_an_error() {
        let error = crate::media::write_json(Path::new("/dev/full"), &"state").unwrap_err();
        assert!(error.to_string().contains("/dev/full"), "{error}");
    }
}
