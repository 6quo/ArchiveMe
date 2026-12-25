//! Windows path rules: case-insensitive comparison, wildcards, and the folders
//! that must never be added to a backup.

use serde::Serialize;
use std::path::{Component, Path, PathBuf};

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
