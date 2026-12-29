//! Windows path rules: case-insensitive comparison, wildcards, and the folders
//! that must never be added to a backup.

use serde::Serialize;
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};

/// Case-insensitive match supporting `*` and `?`.
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            backtrack = Some((pi, ni));
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if let Some((star, matched)) = backtrack {
            pi = star + 1;
            ni = matched + 1;
            backtrack = Some((star, ni));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Every existing path matching `base\pattern`, where any segment of `pattern`
/// may contain wildcards.
pub fn expand(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut found = vec![base.to_path_buf()];
    for segment in pattern.split('\\').filter(|s| !s.is_empty()) {
        found = if segment.contains(['*', '?']) {
            found
                .iter()
                .filter_map(|dir| std::fs::read_dir(dir).ok())
                .flat_map(|entries| entries.flatten())
                .filter(|e| wildcard_match(segment, &e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect()
        } else {
            found.iter().map(|dir| dir.join(segment)).collect()
        };
    }
    found.retain(|p| p.exists());
    found.sort();
    found
}

/// Names Windows gives to devices, whatever their extension.
pub fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim().to_uppercase();
    let numbered = |prefix| {
        let number = stem.strip_prefix(prefix).map(|rest| rest.chars().collect::<Vec<_>>());
        matches!(number.as_deref(), Some(['0'..='9' | '¹' | '²' | '³']))
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || numbered("COM")
        || numbered("LPT")
}

/// Whether a name read from an archive is one plain file or folder name. Others
/// could climb out of a folder, name a device or a hidden stream, or be changed
/// by Windows into another name.
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !is_reserved(name)
}

fn key(path: &Path) -> Vec<String> {
    path.components()
        .filter(|c| !matches!(c, Component::RootDir | Component::CurDir))
        .map(|c| {
            let part = c.as_os_str().to_string_lossy().to_lowercase();
            part.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(part)
        })
        .collect()
}

/// `path` is `ancestor` or lives below it.
pub fn is_within(path: &Path, ancestor: &Path) -> bool {
    key(path).starts_with(&key(ancestor))
}

/// What remains of `path` below `ancestor`; empty when they are the same.
pub fn relative_to(path: &Path, ancestor: &Path) -> Option<PathBuf> {
    is_within(path, ancestor)
        .then(|| path.components().skip(ancestor.components().count()).collect())
}

/// A path as people know it, without the prefix Windows gives to real ones.
pub fn readable(path: &Path) -> String {
    let path = path.display().to_string();
    match (path.strip_prefix(r"\\?\UNC\"), path.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(local)) => local.to_owned(),
        (None, None) => path,
    }
}

/// `path` once links and short names are resolved, even when its last folders do
/// not exist yet.
pub fn real(path: &Path) -> io::Result<PathBuf> {
    for ancestor in path.ancestors() {
        match ancestor.canonicalize() {
            Ok(found) => return Ok(found.join(path.strip_prefix(ancestor).unwrap_or(path))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// Renames a file. Unlike `fs::rename`, fails when the name is taken.
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    move_with(from, to, 0)
}

/// Renames a file over another one, which is lost.
pub fn move_over(from: &Path, to: &Path) -> io::Result<()> {
    move_with(from, to, MOVEFILE_REPLACE_EXISTING)
}

fn move_with(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// An absolute path on a lettered drive, without detours. Anything else, read
/// from an archive, could make Windows contact another computer.
pub fn is_on_a_drive(path: &Path) -> bool {
    let mut parts = path.components();
    let drive = |c| matches!(c, Component::Prefix(p) if matches!(p.kind(), Prefix::Disk(_)));
    parts.next().is_some_and(drive)
        && parts.next() == Some(Component::RootDir)
        && parts.all(|c| matches!(c, Component::Normal(_)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
pub enum FolderRejection {
    #[error("the folder does not exist")]
    NotAFolder,
    #[error("the folder belongs to Windows")]
    SystemFolder,
}

/// Decides whether a user-chosen folder may be backed up.
pub fn check_folder(path: &Path, system_root: &Path) -> Result<(), FolderRejection> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(FolderRejection::NotAFolder);
    }
    // Resolve `..`, links and short names so a detour cannot reach Windows.
    let real = path.canonicalize().map_err(|_| FolderRejection::NotAFolder)?;
    let parts = key(&real);
    let first = parts.get(1).map(String::as_str).unwrap_or_default();
    let forbidden = is_within(&real, system_root)
        || is_within(system_root, &real)
        || first.starts_with('$')
        || matches!(first, "perflogs" | "system volume information" | "recovery")
        || (first == "program files" && parts.get(2).is_some_and(|p| p.starts_with("windows")));
    if forbidden {
        return Err(FolderRejection::SystemFolder);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.kdbx", "Coffre.KDBX"));
        assert!(wildcard_match("PyCharm*", "PyCharm2026.1"));
        assert!(wildcard_match("*ransomguard*", "x_RansomGuard_1"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(wildcard_match("*a*b", "xaab"));
        assert!(!wildcard_match("*.kdbx", "coffre.kdbx.bak"));
        assert!(!wildcard_match("", "x"));
    }

    #[test]
    fn plain_names_stay_where_they_are_put() {
        for name in ["a.txt", ".gitconfig", "été 日本", "a..b", "console", "com10.txt", "~$x.docx"]
        {
            assert!(is_plain_name(name), "{name}");
        }
        for name in [
            "",
            ".",
            "..",
            "...",
            "a.",
            "a ",
            "a:b",
            "a.txt::$DATA",
            "C:",
            r"a\b",
            "a/b",
            "a*",
            "a?",
            "a|b",
            "a\0",
            "a\n",
            "nul",
            "NUL.txt",
            "Com1",
            "lpt¹.doc",
            "CONIN$",
            "aux .txt",
        ] {
            assert!(!is_plain_name(name), "{name:?}");
        }
    }

    #[test]
    fn only_plain_paths_on_a_drive_are_probed() {
        for path in [r"C:\a", r"d:\", r"C:\a b\é"] {
            assert!(is_on_a_drive(Path::new(path)), "{path}");
        }
        for path in [
            "",
            "a",
            r"\a",
            "C:a",
            r"\\host\share\a",
            r"\\?\UNC\host\a",
            r"\\.\pipe\a",
            r"C:\a\..\b",
        ] {
            assert!(!is_on_a_drive(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn containment_is_by_component_and_ignores_case() {
        let p = Path::new;
        assert!(is_within(p(r"C:\Data\Sub"), p(r"c:\data")));
        assert!(is_within(p(r"\\?\C:\Data"), p(r"C:\Data")));
        assert!(!is_within(p(r"C:\Database"), p(r"C:\Data")));
    }

    #[test]
    fn system_folders_are_rejected() {
        let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let check = |p: &Path| check_folder(p, &root);
        assert_eq!(check(&root), Err(FolderRejection::SystemFolder));
        assert_eq!(check(&root.join("System32")), Err(FolderRejection::SystemFolder));
        // The drive that contains Windows, too.
        assert_eq!(check(root.parent().unwrap()), Err(FolderRejection::SystemFolder));
        assert_eq!(check(Path::new("relative")), Err(FolderRejection::NotAFolder));
        let ok = tempfile::tempdir().unwrap();
        assert_eq!(check(ok.path()), Ok(()));
        // A detour through `..` does not help.
        let detour = ok.path().join(r"..\..\..\..\..\..\..\..\..\..\..").join(&root);
        assert_eq!(check(&detour), Err(FolderRejection::SystemFolder));
    }
}
