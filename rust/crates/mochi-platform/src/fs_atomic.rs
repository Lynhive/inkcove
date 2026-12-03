//! Same-directory staging and atomic publication of complete files.
//!
//! Callers retain their locks and optimistic checks around the final commit;
//! publication alone does not serialize read/modify/write transactions.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const STAGING_PREFIX: &str = ".~mochi-atomic-";

/// Replace a destination entry with a staged file on the same volume.
/// An absent destination is created; an existing destination is replaced.
#[cfg(not(windows))]
pub fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

/// Publish without overwriting an existing destination. On Unix the source is
/// retained as a second hard link; on Windows it is moved. Callers own cleanup.
#[cfg(not(windows))]
pub fn publish_new_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(source, destination)
}

#[cfg(windows)]
pub fn publish_new_file(source: &Path, destination: &Path) -> io::Result<()> {
    move_file_windows(source, destination, false)
}

#[cfg(windows)]
pub fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    move_file_windows(source, destination, true)
}

#[cfg(windows)]
fn move_file_windows(source: &Path, destination: &Path, overwrite: bool) -> io::Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, target: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let flags = MOVEFILE_WRITE_THROUGH
        | if overwrite {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    let source = crate::utf16::os_wide_null(source);
    let destination = crate::utf16::os_wide_null(destination);
    retry_windows(|| {
        // SAFETY: both buffers are NUL-terminated and remain valid for this call.
        unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), flags) }
    })
}

/// Preserve the Windows destination's ACL and ReplaceFile metadata. On Windows
/// an absent destination is an error. Unix uses its atomic rename semantics.
#[cfg(windows)]
pub fn replace_existing_file(source: &Path, destination: &Path) -> io::Result<()> {
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(
            destination: *const u16,
            source: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let source = crate::utf16::os_wide_null(source);
    let destination = crate::utf16::os_wide_null(destination);
    retry_windows(|| {
        // SAFETY: paths are NUL-terminated buffers; optional pointers are null.
        unsafe {
            ReplaceFileW(
                destination.as_ptr(),
                source.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        }
    })
}

#[cfg(not(windows))]
pub fn replace_existing_file(source: &Path, destination: &Path) -> io::Result<()> {
    replace_file(source, destination)
}

#[cfg(windows)]
fn retry_windows(mut operation: impl FnMut() -> i32) -> io::Result<()> {
    for attempt in 0..=40 {
        if operation() != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(5 | 32 | 33)) || attempt == 40 {
            return Err(error);
        }
        std::thread::sleep(std::time::Duration::from_millis(
            (5 * (attempt + 1)).min(25),
        ));
    }
    unreachable!()
}

/// An exclusively created staging file. Drop closes the handle before removing
/// exactly this file, including when writing or committing fails.
pub struct StagedFile {
    file: Option<File>,
    path: PathBuf,
    cleanup: bool,
}

impl StagedFile {
    pub fn new(target: &Path) -> io::Result<Self> {
        Self::with_prefix(target, STAGING_PREFIX)
    }

    /// Keep caller-specific staging names out of its file watcher.
    pub fn with_prefix(target: &Path, prefix: &str) -> io::Result<Self> {
        if prefix.contains(['/', '\\']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid staging prefix",
            ));
        }
        let parent = target
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for _ in 0..64 {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "{prefix}{}-{nonce}-{sequence}.tmp",
                std::process::id()
            ));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        file: Some(file),
                        path,
                        cleanup: true,
                    })
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free staging filename",
        ))
    }

    pub fn file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("staging file is open")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn finish(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.take() {
            file.sync_all()?;
        }
        Ok(())
    }

    pub fn commit(self, target: &Path) -> io::Result<()> {
        self.commit_with(|source| replace_file(source, target))
    }

    /// Flush and close before a caller's final validation/commit section.
    pub fn commit_with(
        mut self,
        operation: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        self.finish()?;
        operation(&self.path)?;
        self.cleanup = false;
        Ok(())
    }

    /// Publish a new filename atomically. A racing creator, including another
    /// process or a symlink at the target, causes AlreadyExists without changes.
    pub fn commit_new(mut self, target: &Path) -> io::Result<()> {
        self.finish()?;
        publish_new_file(&self.path, target)?;
        // Unix leaves the staging hard link. Windows has consumed the source;
        // never unlink that name after another writer could recreate it.
        #[cfg(windows)]
        {
            self.cleanup = false;
        }
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        self.file.take();
        if self.cleanup {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn write_atomic(path: impl AsRef<Path>, bytes: &[u8]) -> io::Result<()> {
    let path = path.as_ref();
    let mut staged = StagedFile::new(path)?;
    staged.file_mut().write_all(bytes)?;
    staged.commit(path)
}

pub fn write_new_atomic(path: impl AsRef<Path>, bytes: &[u8]) -> io::Result<()> {
    let path = path.as_ref();
    let mut staged = StagedFile::new(path)?;
    staged.file_mut().write_all(bytes)?;
    staged.commit_new(path)
}

pub fn write_str_atomic(path: impl AsRef<Path>, text: &str) -> io::Result<()> {
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_preserves_existing_files_and_cleans_owned_staging() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("state.json");
        write_atomic(&target, b"old").unwrap();
        assert_eq!(
            write_new_atomic(&target, b"new").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&target).unwrap(), b"old");
        write_atomic(&target, b"updated").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"updated");
        let staged = StagedFile::new(&target).unwrap();
        let temporary = staged.path().to_path_buf();
        drop(staged);
        assert!(!temporary.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn only_one_concurrent_creator_publishes_complete_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("new.json");
        let start = std::sync::Arc::new(std::sync::Barrier::new(3));
        let workers: Vec<_> = [b'a', b'b']
            .into_iter()
            .map(|byte| {
                let target = target.clone();
                let start = start.clone();
                std::thread::spawn(move || {
                    let bytes = vec![byte; 64 * 1024];
                    start.wait();
                    write_new_atomic(target, &bytes)
                })
            })
            .collect();
        start.wait();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter_map(|result| result.as_ref().err())
                .next()
                .unwrap()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        let actual = fs::read(target).unwrap();
        assert_eq!(actual.len(), 64 * 1024);
        assert!(actual.iter().all(|byte| *byte == actual[0]));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_commit_keeps_destination_and_removes_staging() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("directory");
        fs::create_dir(&target).unwrap();
        assert!(write_atomic(&target, b"bytes").is_err());
        assert!(target.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
