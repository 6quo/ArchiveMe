//! The folder backups are written to, and how they are named.

use crate::archive::is_archiveme_archive;
use serde::Serialize;
use std::{os::windows::ffi::OsStrExt, path::Path, time::UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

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

    let stem = name.split('.').next().unwrap_or_default().trim().to_uppercase();
    let numbered =
        |prefix| stem.strip_prefix(prefix).is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || numbered("COM")
        || numbered("LPT");
    if name.is_empty() {
        default_name()
    } else if reserved {
        format!("backup_{name}")
    } else {
        name
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastBackup {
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
    pub last_backup: Option<LastBackup>,
}

pub fn inspect(folder: &Path) -> DestinationInfo {
    DestinationInfo {
        exists: folder.is_dir(),
        free_bytes: free_space(folder),
        last_backup: last_backup(folder),
    }
}

fn free_space(folder: &Path) -> Option<u64> {
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and `free` outlives the call; the two
    // other out-pointers are documented as optional.
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (ok != 0).then_some(free)
}

fn last_backup(folder: &Path) -> Option<LastBackup> {
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|e| is_archiveme_archive(&e.path()))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some(LastBackup {
                name: e.file_name().to_string_lossy().into_owned(),
                bytes: meta.len(),
                modified: modified.as_millis() as u64,
            })
        })
        .max_by_key(|b| b.modified)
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
}
