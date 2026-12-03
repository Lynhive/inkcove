//! 跨平台文件系统稳定对象标识（Windows 文件索引 / Unix dev+ino）。
//!
//! 用于在同步扫描时识别“同周期内重命名/移动甚至同时改内容”的文件与文件夹，
//! 保留既有 `FileId` 与历史链路，避免大目录改名退化为全量删建。
use std::path::Path;

/// Returns a stable per-volume filesystem identifier for a file or directory,
/// or `None` for symlinks, unreadable paths, or unsupported filesystems.
pub fn file_id_of(path: &Path) -> Option<String> {
    platform_file_id(path)
}

#[cfg(windows)]
fn platform_file_id(path: &Path) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide: Vec<u16> = mochi_platform::utf16::os_wide_null(path);
    // SAFETY: `wide` is null-terminated; desired access `0` performs metadata-only open
    // with full sharing flags and closes the handle unconditionally below.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: POD struct initialized to zero before passing to GetFileInformationByHandle.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return None;
    }
    if info.dwVolumeSerialNumber == 0 && info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return None;
    }
    Some(format!(
        "{:08x}:{:08x}{:08x}",
        info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
    ))
}

#[cfg(unix)]
fn platform_file_id(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    Some(format!("{:016x}:{:016x}", meta.dev(), meta.ino()))
}

#[cfg(not(any(windows, unix)))]
fn platform_file_id(_path: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_folder_ids_survive_rename_and_in_place_edit() {
        let dir = tempfile::tempdir().unwrap();
        let file_a = dir.path().join("alpha.md");
        let file_b = dir.path().join("beta.md");
        std::fs::write(&file_a, "same").unwrap();
        std::fs::write(&file_b, "same").unwrap();

        let id_a = file_id_of(&file_a);
        let id_b = file_id_of(&file_b);
        if id_a.is_none() {
            // Filesystem without persistent file index (e.g. virtual drive); skip index checks.
            return;
        }
        assert_ne!(id_a, id_b, "distinct files must have distinct fs ids");

        let sub = dir.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let sub_id = file_id_of(&sub).unwrap();

        let moved_file = sub.join("renamed.md");
        std::fs::rename(&file_a, &moved_file).unwrap();
        std::fs::write(&moved_file, "edited after rename").unwrap();
        assert_eq!(file_id_of(&moved_file), id_a);

        let moved_sub = dir.path().join("sub_renamed");
        std::fs::rename(&sub, &moved_sub).unwrap();
        assert_eq!(file_id_of(&moved_sub).as_ref(), Some(&sub_id));
        assert_eq!(file_id_of(&moved_sub.join("renamed.md")), id_a);
    }
}
