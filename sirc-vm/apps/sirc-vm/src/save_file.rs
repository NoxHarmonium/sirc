//! The file that stands in for the battery of a cartridge's save RAM: what the RAM holds when the
//! console is switched on, and where it goes when the run ends.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
};

use sircle_machine::check_save_ram_place;

/// `--cartridge-save ADDRESS:WORDS:FILE`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveFile {
    /// The bus address of the save RAM's first word.
    pub address: u32,
    /// Its size in 16-bit words. The file is twice this many bytes, big endian.
    pub words: u32,
    pub path: PathBuf,
}

impl FromStr for SaveFile {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let format_error = || {
            format!(
                "'{value}' is not <address>:<words>:<file>, the first two hexadecimal, for example \
                 500000:8000:game.sav"
            )
        };
        // The file is last so that it may have colons in it.
        let mut parts = value.splitn(3, ':');
        let mut number = || {
            parts
                .next()
                .and_then(|part| u32::from_str_radix(part, 16).ok())
                .ok_or_else(format_error)
        };
        let address = number()?;
        let words = number()?;
        let path = parts
            .next()
            .filter(|path| !path.is_empty())
            .ok_or_else(format_error)?;
        check_save_ram_place(address, words)?;
        Ok(Self {
            address,
            words,
            path: path.into(),
        })
    }
}

impl SaveFile {
    /// What the save RAM holds at switch on. A file that is not there yet is an empty (all zero)
    /// RAM.
    ///
    /// # Errors
    /// Returns a message if the file cannot be read, is not the size of the RAM, or is missing
    /// from a directory that does not exist, where it could not be written at the end either.
    pub fn load(&self) -> Result<Vec<u8>, String> {
        let bytes = self.words as usize * 2;
        let name = self.path.display();
        match fs::read(&self.path) {
            Ok(contents) if contents.len() == bytes => Ok(contents),
            Ok(contents) => Err(format!(
                "the save file {name} is {} bytes but a save RAM of 0x{:X} words is {bytes} bytes; \
                 it has been left as it is",
                contents.len(),
                self.words
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self.path.is_symlink() {
                    Err(format!(
                        "the save file {name} is a link to a file that is not there"
                    ))
                } else if directory_of(&self.path).is_dir() {
                    Ok(vec![0; bytes])
                } else {
                    Err(format!(
                        "the directory of the save file {name} does not exist"
                    ))
                }
            }
            Err(error) => Err(format!("could not read the save file {name}: {error}")),
        }
    }

    /// Writes the RAM back. The new contents are written to a new file beside this one and moved
    /// over it, so that a failure part of the way leaves the last save as it was. A link stays,
    /// with the file it names changed, and a file that was there keeps its permissions.
    ///
    /// # Errors
    /// Returns the error from writing or renaming, or if the path has become a link to nothing.
    pub fn store(&self, contents: &[u8]) -> io::Result<()> {
        let target = match fs::canonicalize(&self.path) {
            Ok(target) => target,
            // Moving over it would turn the link into a file.
            Err(error) if self.path.is_symlink() => return Err(error),
            Err(_) => self.path.clone(),
        };
        let mut builder = tempfile::Builder::new();
        // What any new file gets, less the umask. A temporary file is otherwise private.
        #[cfg(unix)]
        builder.permissions(fs::Permissions::from_mode(0o666));
        // A name nothing has, and the file is removed if it does not get as far as the rename.
        let mut temporary = builder.tempfile_in(directory_of(&target))?;
        io::Write::write_all(&mut temporary, contents)?;
        if let Ok(old) = fs::metadata(&target) {
            temporary.as_file().set_permissions(old.permissions())?;
        }
        temporary.as_file().sync_all()?;
        temporary.persist(&target)?;
        Ok(())
    }
}

/// The directory a file is in, `.` for a bare name.
fn directory_of(path: &Path) -> &Path {
    path.parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(path: impl Into<PathBuf>) -> SaveFile {
        SaveFile {
            address: 0x41_0000,
            words: 2,
            path: path.into(),
        }
    }

    #[test]
    fn the_option_is_an_address_a_size_and_a_file() {
        assert_eq!("410000:2:game.sav".parse(), Ok(save("game.sav")));
        assert_eq!("410000:2:C:\\a.sav".parse(), Ok(save("C:\\a.sav")));
        for bad in ["410000:2", "410000:2:", "41000g:2:a", "game.sav"] {
            assert!(bad.parse::<SaveFile>().is_err(), "{bad}");
        }
        // Below the words the system ROM checks.
        assert!("400000:2:a".parse::<SaveFile>().is_err());
    }

    #[test]
    fn a_missing_file_is_an_empty_ram_and_what_is_stored_is_what_loads() {
        let dir = tempfile::tempdir().unwrap();
        let file = save(dir.path().join("game.sav"));
        assert_eq!(file.load(), Ok(vec![0; 4]));
        assert!(!file.path.exists(), "loading does not make the file");
        file.store(&[1, 2, 3, 4]).unwrap();
        assert_eq!(file.load(), Ok(vec![1, 2, 3, 4]));
        // Nothing is left beside it.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_of_the_wrong_size_or_in_no_directory_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        for length in [0, 3, 5] {
            let file = save(dir.path().join("game.sav"));
            fs::write(&file.path, vec![7; length]).unwrap();
            let error = file.load().unwrap_err();
            assert!(error.contains("4 bytes"), "{error}");
            assert_eq!(fs::read(&file.path).unwrap(), vec![7; length]);
        }
        let error = save(dir.path().join("no/game.sav")).load().unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
    }

    #[test]
    fn storing_leaves_the_files_beside_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = save(dir.path().join("game.sav"));
        // The name the temporary file once had.
        let beside = dir
            .path()
            .join(format!("game.sav.{}.tmp", std::process::id()));
        fs::write(&beside, b"mine").unwrap();
        file.store(&[1, 2, 3, 4]).unwrap();
        assert_eq!(fs::read(&beside).unwrap(), b"mine");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_and_a_link_to_nothing_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.sav");
        let file = save(dir.path().join("game.sav"));
        std::os::unix::fs::symlink(&real, &file.path).unwrap();
        let error = file.load().unwrap_err();
        assert!(error.contains("not there"), "{error}");
        assert!(file.store(&[1, 2, 3, 4]).is_err());
        assert!(file.path.is_symlink() && !real.exists());

        fs::write(&real, [0; 4]).unwrap();
        file.store(&[1, 2, 3, 4]).unwrap();
        assert!(file.path.is_symlink());
        assert_eq!(fs::read(&real).unwrap(), [1, 2, 3, 4]);
    }

    #[cfg(unix)]
    #[test]
    fn a_save_keeps_its_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let file = save(dir.path().join("game.sav"));
        for mode in [0o600, 0o640] {
            fs::write(&file.path, [0; 4]).unwrap();
            fs::set_permissions(&file.path, fs::Permissions::from_mode(mode)).unwrap();
            file.store(&[1, 2, 3, 4]).unwrap();
            let kept = fs::metadata(&file.path).unwrap().permissions().mode();
            assert_eq!(kept & 0o777, mode);
        }
    }
}
