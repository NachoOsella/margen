//! A directory held open, so a path validated once cannot be swapped for a symlink before use.
//!
//! On Linux and macOS every operation goes through the open directory with `O_NOFOLLOW`
//! (`openat`, `renameat`, `unlinkat`). Elsewhere the fallback re-checks each component with
//! `symlink_metadata` immediately before using it, which narrows the race but does not close it.

use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Dir,
    Other,
}

fn not_a_plain_folder() -> io::Error {
    io::Error::new(io::ErrorKind::NotADirectory, "not a plain folder")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) use portable::Dir;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use unix::Dir;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix {
    use super::{Kind, not_a_plain_folder};
    use rustix::fs::{
        AtFlags, FileType, Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with, statat,
        unlinkat,
    };
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::path::Path;

    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    pub(crate) struct Dir {
        fd: OwnedFd,
    }

    impl Dir {
        /// Opens a folder by path, following symlinks. Use only for a canonical root.
        pub(crate) fn open_root(path: &Path) -> io::Result<Self> {
            let fd = openat(
                rustix::fs::CWD,
                path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            Ok(Self { fd })
        }

        /// Opens a direct child folder. Fails when it is a symlink or not a folder.
        pub(crate) fn open_dir(&self, name: &str) -> io::Result<Self> {
            let fd = openat(&self.fd, name, DIR_FLAGS, Mode::empty()).map_err(|errno| {
                if errno == rustix::io::Errno::LOOP || errno == rustix::io::Errno::NOTDIR {
                    not_a_plain_folder()
                } else {
                    io::Error::from(errno)
                }
            })?;
            Ok(Self { fd })
        }

        /// Opens the folder at `relative`, creating missing ones, never following a symlink.
        pub(crate) fn create_dir_all(&self, relative: &str) -> io::Result<Self> {
            let mut current = self.open_dir(".")?;
            for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
                match mkdirat(&current.fd, segment, Mode::from_bits_truncate(0o755)) {
                    Ok(()) => {}
                    Err(errno) if errno == rustix::io::Errno::EXIST => {}
                    Err(errno) => return Err(errno.into()),
                }
                current = current.open_dir(segment)?;
            }
            Ok(current)
        }

        /// Opens the existing folder at `relative`, never following a symlink.
        pub(crate) fn open_path(&self, relative: &str) -> io::Result<Self> {
            let mut current = self.open_dir(".")?;
            for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
                current = current.open_dir(segment)?;
            }
            Ok(current)
        }

        pub(crate) fn kind(&self, name: &str) -> io::Result<Kind> {
            let stat = statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
            Ok(match FileType::from_raw_mode(stat.st_mode) {
                FileType::RegularFile => Kind::File,
                FileType::Directory => Kind::Dir,
                _ => Kind::Other,
            })
        }

        pub(crate) fn entries(&self) -> io::Result<Vec<(String, Kind)>> {
            let mut out = Vec::new();
            for entry in rustix::fs::Dir::read_from(&self.fd)? {
                let entry = entry?;
                let Ok(name) = entry.file_name().to_str() else {
                    continue;
                };
                if name == "." || name == ".." {
                    continue;
                }
                let name = name.to_owned();
                let kind = self.kind(&name)?;
                out.push((name, kind));
            }
            Ok(out)
        }

        /// Reads the start of a regular file. A symlink, folder, FIFO, socket or device fails
        /// with `InvalidData` without blocking: the non-blocking open cannot wait for a FIFO
        /// writer, and the type is checked on the opened descriptor before reading.
        pub(crate) fn read_to_string(&self, name: &str) -> io::Result<String> {
            let fd = openat(
                &self.fd,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|errno| {
                if errno == rustix::io::Errno::LOOP {
                    io::ErrorKind::InvalidData.into()
                } else {
                    io::Error::from(errno)
                }
            })?;
            let stat = rustix::fs::fstat(&fd)?;
            if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut text = String::new();
            File::from(fd).take(4096).read_to_string(&mut text)?;
            Ok(text)
        }

        /// Makes the entries of this folder durable.
        pub(crate) fn sync(&self) -> io::Result<()> {
            Ok(rustix::fs::fsync(&self.fd)?)
        }

        /// Creates a file that must not exist yet, and syncs it.
        pub(crate) fn create_new(&self, name: &str, contents: &[u8]) -> io::Result<()> {
            let fd = openat(
                &self.fd,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_bits_truncate(0o644),
            )?;
            let mut file = File::from(fd);
            file.write_all(contents)?;
            file.sync_all()
        }

        pub(crate) fn remove_file(&self, name: &str) -> io::Result<()> {
            Ok(unlinkat(&self.fd, name, AtFlags::empty())?)
        }

        /// Moves `from` in this folder to `to` in `target`, failing when `to` exists.
        pub(crate) fn rename_noreplace(
            &self,
            from: &str,
            target: &Dir,
            to: &str,
        ) -> io::Result<()> {
            use crate::local::{NO_RENAME_NOREPLACE, noreplace_unsupported, test_flag};
            let renamed = if test_flag(&NO_RENAME_NOREPLACE) {
                Err(rustix::io::Errno::INVAL)
            } else {
                renameat_with(&self.fd, from, &target.fd, to, RenameFlags::NOREPLACE)
            };
            match renamed {
                Ok(()) => Ok(()),
                // Same fallback as `local::rename_noreplace`: link and unlink a file; a folder
                // is renamed only after checking the name is free, which can at worst replace
                // an empty folder.
                Err(errno) if noreplace_unsupported(errno) => {
                    if self.kind(from)? == Kind::Dir {
                        match target.kind(to) {
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                            Err(error) => return Err(error),
                        }
                        return Ok(rustix::fs::renameat(&self.fd, from, &target.fd, to)?);
                    }
                    rustix::fs::linkat(&self.fd, from, &target.fd, to, AtFlags::empty())?;
                    if let Err(errno) = unlinkat(&self.fd, from, AtFlags::empty()) {
                        let _ = unlinkat(&target.fd, to, AtFlags::empty());
                        return Err(errno.into());
                    }
                    Ok(())
                }
                Err(errno) => Err(errno.into()),
            }
        }

        /// Atomically swaps two children of this folder. Both must exist.
        pub(crate) fn exchange(&self, first: &str, second: &str) -> io::Result<()> {
            Ok(renameat_with(
                &self.fd,
                first,
                &self.fd,
                second,
                RenameFlags::EXCHANGE,
            )?)
        }

        /// Removes a child file, or a child folder with everything in it. Symlinks are unlinked,
        /// never followed.
        pub(crate) fn remove_tree(&self, name: &str) -> io::Result<()> {
            if self.kind(name)? == Kind::Dir {
                let child = self.open_dir(name)?;
                for (entry, _) in child.entries()? {
                    child.remove_tree(&entry)?;
                }
                Ok(unlinkat(&self.fd, name, AtFlags::REMOVEDIR)?)
            } else {
                self.remove_file(name)
            }
        }

        /// Removes the child folder and its subfolders, but only the empty ones.
        pub(crate) fn remove_empty_tree(&self, name: &str) {
            if let Ok(child) = self.open_dir(name) {
                for (entry, kind) in child.entries().unwrap_or_default() {
                    if kind == Kind::Dir {
                        child.remove_empty_tree(&entry);
                    }
                }
            }
            let _ = unlinkat(&self.fd, name, AtFlags::REMOVEDIR);
        }

        pub(crate) fn size(&self) -> u64 {
            let mut total = 0;
            for (name, kind) in self.entries().unwrap_or_default() {
                match kind {
                    Kind::Dir => total += self.open_dir(&name).map_or(0, |child| child.size()),
                    Kind::File => {
                        total += statat(&self.fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                            .map_or(0, |stat| u64::try_from(stat.st_size).unwrap_or(0));
                    }
                    Kind::Other => {}
                }
            }
            total
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod portable {
    use super::{Kind, not_a_plain_folder};
    use crate::local::rename_noreplace;
    use std::fs;
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};

    pub(crate) struct Dir {
        path: PathBuf,
    }

    impl Dir {
        pub(crate) fn open_root(path: &Path) -> io::Result<Self> {
            Ok(Self {
                path: path.to_owned(),
            })
        }

        pub(crate) fn open_dir(&self, name: &str) -> io::Result<Self> {
            let path = self.path.join(name);
            if fs::symlink_metadata(&path)?.is_dir() {
                Ok(Self { path })
            } else {
                Err(not_a_plain_folder())
            }
        }

        pub(crate) fn create_dir_all(&self, relative: &str) -> io::Result<Self> {
            let mut current = Self {
                path: self.path.clone(),
            };
            for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
                match fs::create_dir(current.path.join(segment)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                current = current.open_dir(segment)?;
            }
            Ok(current)
        }

        pub(crate) fn open_path(&self, relative: &str) -> io::Result<Self> {
            let mut current = Self {
                path: self.path.clone(),
            };
            for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
                current = current.open_dir(segment)?;
            }
            Ok(current)
        }

        pub(crate) fn kind(&self, name: &str) -> io::Result<Kind> {
            let file_type = fs::symlink_metadata(self.path.join(name))?.file_type();
            Ok(if file_type.is_dir() {
                Kind::Dir
            } else if file_type.is_file() {
                Kind::File
            } else {
                Kind::Other
            })
        }

        pub(crate) fn entries(&self) -> io::Result<Vec<(String, Kind)>> {
            let mut out = Vec::new();
            for entry in fs::read_dir(&self.path)? {
                let Ok(name) = entry?.file_name().into_string() else {
                    continue;
                };
                let kind = self.kind(&name)?;
                out.push((name, kind));
            }
            Ok(out)
        }

        pub(crate) fn read_to_string(&self, name: &str) -> io::Result<String> {
            use std::io::Read;
            if self.kind(name)? != Kind::File {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let file = fs::File::open(self.path.join(name))?;
            if !file.metadata()?.is_file() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut text = String::new();
            file.take(4096).read_to_string(&mut text)?;
            Ok(text)
        }

        pub(crate) fn sync(&self) -> io::Result<()> {
            #[cfg(unix)]
            fs::File::open(&self.path)?.sync_all()?;
            Ok(())
        }

        pub(crate) fn create_new(&self, name: &str, contents: &[u8]) -> io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.path.join(name))?;
            file.write_all(contents)?;
            file.sync_all()
        }

        pub(crate) fn remove_file(&self, name: &str) -> io::Result<()> {
            fs::remove_file(self.path.join(name))
        }

        pub(crate) fn rename_noreplace(
            &self,
            from: &str,
            target: &Dir,
            to: &str,
        ) -> io::Result<()> {
            rename_noreplace(&self.path.join(from), &target.path.join(to))
        }

        pub(crate) fn remove_tree(&self, name: &str) -> io::Result<()> {
            if self.kind(name)? == Kind::Dir {
                let child = self.open_dir(name)?;
                for (entry, _) in child.entries()? {
                    child.remove_tree(&entry)?;
                }
                fs::remove_dir(self.path.join(name))
            } else {
                self.remove_file(name)
            }
        }

        pub(crate) fn remove_empty_tree(&self, name: &str) {
            if let Ok(child) = self.open_dir(name) {
                for (entry, kind) in child.entries().unwrap_or_default() {
                    if kind == Kind::Dir {
                        child.remove_empty_tree(&entry);
                    }
                }
            }
            let _ = fs::remove_dir(self.path.join(name));
        }

        pub(crate) fn size(&self) -> u64 {
            let mut total = 0;
            for (name, kind) in self.entries().unwrap_or_default() {
                match kind {
                    Kind::Dir => total += self.open_dir(&name).map_or(0, |child| child.size()),
                    Kind::File => {
                        total += fs::symlink_metadata(self.path.join(&name))
                            .map_or(0, |metadata| metadata.len());
                    }
                    Kind::Other => {}
                }
            }
            total
        }
    }
}
