//! The file of what you have added. One service at a time holds it, and it is never written over
//! if something else has changed it.

use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind, Write as _};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DataFile {
    /// The file itself, with any link to it followed.
    target: PathBuf,
    /// Held, and so locked, for as long as this is.
    _lock: File,
}

impl DataFile {
    /// Takes the file at `path`, which need not be there yet.
    pub fn open(path: &Path) -> io::Result<Self> {
        let target = match fs::canonicalize(path) {
            Ok(target) => target,
            // Writing would turn a link to nothing into a file.
            Err(error) if path.is_symlink() => return Err(error),
            Err(error) if error.kind() == ErrorKind::NotFound => path.to_path_buf(),
            Err(error) => return Err(error),
        };
        // A file beside it is locked, as the file itself is replaced by each write.
        let mut beside = target.clone().into_os_string();
        beside.push(".lock");
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(beside)?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => {
                io::Error::new(ErrorKind::WouldBlock, "another sircnet is using it")
            }
            TryLockError::Error(error) => error,
        })?;
        Ok(Self {
            target,
            _lock: lock,
        })
    }

    /// What it holds, which is nothing if it is not there.
    pub fn read(&self) -> io::Result<String> {
        match fs::read_to_string(&self.target) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
            held => held,
        }
    }

    /// Replaces `old` with `new`, or fails if the file no longer holds `old`. The new contents are
    /// written to a new file beside it and moved over it, so that a failure part of the way leaves
    /// it as it was. It keeps its permissions.
    pub fn replace(&self, old: &str, new: &str) -> io::Result<()> {
        if self.read()? != old {
            return Err(io::Error::other(
                "it has been changed since it was read; restart to take the changes in",
            ));
        }
        let directory = self
            .target
            .parent()
            .filter(|directory| !directory.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut builder = tempfile::Builder::new();
        // What any new file gets, less the umask. A temporary file is otherwise private.
        #[cfg(unix)]
        builder.permissions(fs::Permissions::from_mode(0o666));
        // A name nothing has, and the file is removed if it does not get as far as the rename.
        let mut temporary = builder.tempfile_in(directory)?;
        temporary.write_all(new.as_bytes())?;
        if let Ok(metadata) = fs::metadata(&self.target) {
            temporary
                .as_file()
                .set_permissions(metadata.permissions())?;
        }
        temporary.as_file().sync_all()?;
        temporary.persist(&self.target)?;
        Ok(())
    }
}
