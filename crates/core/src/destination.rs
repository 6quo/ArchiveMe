//! The folder backups are written to, and how they are named.

use crate::{archive::is_archiveme_archive, paths};
use serde::Serialize;
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumePathNameW};

pub fn default_name() -> String {
    chrono::Local::now().format("backup_%Y%m%d_%H%M%S").to_string()
}

/// Turns user input into a valid Windows file name, without extension.
pub fn sanitize_name(input: &str) -> String {
    let mut name: String =
        input.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).collect();
    name = name.trim().to_owned();
    if name.to_lowercase().ends_with(".zip") {
        name.truncate(name.len() - 4);
    }
    let name: String = name.chars().take(200).collect();
    let name = name.trim_matches([' ', '.']).to_owned();

    if name.is_empty() {
        default_name()
    } else if paths::is_reserved(&name) {
        format!("backup_{name}")
    } else {
        name
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveFile {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    /// Unix time in milliseconds.
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationInfo {
    pub exists: bool,
    pub free_bytes: Option<u64>,
    pub last_backup: Option<ArchiveFile>,
}

pub fn inspect(folder: &Path) -> DestinationInfo {
    DestinationInfo {
        exists: folder.is_dir(),
        free_bytes: free_space(folder),
        last_backup: archives(folder).ok().and_then(|found| found.into_iter().next()),
    }
}

/// `None` when the disk does not say, or is not there.
pub fn free_space(folder: &Path) -> Option<u64> {
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and `free` outlives the call; the two
    // other out-pointers are documented as optional.
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (ok != 0).then_some(free)
}

/// The disk a path is or would be on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub root: PathBuf,
    pub free: u64,
}

/// `path` need not exist, but links in it must be resolved already.
pub fn disk(path: &Path) -> Option<Disk> {
    let existing = path.ancestors().find(|p| p.is_dir())?;
    Some(Disk { root: volume_root(existing)?, free: free_space(existing)? })
}

/// The root of the disk an existing path is on.
pub(crate) fn volume_root(existing: &Path) -> Option<PathBuf> {
    let wide: Vec<u16> = existing.as_os_str().encode_wide().chain([0]).collect();
    let mut root = vec![0u16; wide.len().max(260)];
    // SAFETY: `wide` is NUL-terminated and `root` has the length given.
    if unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0 {
        return None;
    }
    let length = root.iter().position(|&c| c == 0)?;
    let root = String::from_utf16_lossy(&root[..length]);
    Some(PathBuf::from(root.strip_prefix(r"\\?\").unwrap_or(&root)))
}

/// The archives directly in `folder`, newest first.
pub fn archives(folder: &Path) -> io::Result<Vec<ArchiveFile>> {
    let mut found: Vec<_> = std::fs::read_dir(folder)?
        .flatten()
        .filter(|e| is_archiveme_archive(&e.path()))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some(ArchiveFile {
                path: e.path(),
                name: e.file_name().to_string_lossy().into_owned(),
                bytes: meta.len(),
                modified: modified.as_millis() as u64,
            })
        })
        .collect();
    found.sort_by_key(|archive| std::cmp::Reverse(archive.modified));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_valid() {
        assert_eq!(sanitize_name("Photos été (2026).zip"), "Photos été (2026)");
        assert_eq!(sanitize_name(r"..\..\evil"), "evil");
        assert_eq!(sanitize_name("a:b*c?"), "abc");
        assert_eq!(sanitize_name("nul"), "backup_nul");
        assert_eq!(sanitize_name("COM1.txt"), "backup_COM1.txt");
        assert_eq!(sanitize_name("console"), "console");
        assert!(sanitize_name(" ... ").starts_with("backup_"));
        assert_eq!(sanitize_name(&"é".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn free_space_of_a_real_folder() {
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
        assert_eq!(free_space(Path::new(r"C:\does\not\exist")), None);
    }

    #[test]
    fn the_disk_of_a_folder_that_does_not_exist_yet() {
        let real = std::env::temp_dir().canonicalize().unwrap().join(r"not\yet");
        let disk = disk(&real).unwrap();
        assert!(disk.free > 0);
        // `C:\`: short enough to be shown.
        assert_eq!(disk.root.as_os_str().len(), 3, "{disk:?}");
    }
}
