//! The presets: well-known folders and application data worth backing up.

use crate::paths;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Where Windows keeps things for the current user. Asking Windows rather than
/// assuming `%USERPROFILE%\Documents` matters: OneDrive relocates these folders.
#[derive(Debug, Clone)]
pub struct Locations {
    pub home: PathBuf,
    pub documents: PathBuf,
    pub desktop: PathBuf,
    pub downloads: PathBuf,
    pub roaming: PathBuf,
    pub local: PathBuf,
    pub system_root: PathBuf,
}

impl Locations {
    pub fn from_system() -> Option<Self> {
        let home = dirs::home_dir()?;
        Some(Self {
            documents: dirs::document_dir().unwrap_or_else(|| home.join("Documents")),
            desktop: dirs::desktop_dir().unwrap_or_else(|| home.join("Desktop")),
            downloads: dirs::download_dir().unwrap_or_else(|| home.join("Downloads")),
            roaming: dirs::config_dir()?,
            local: dirs::data_local_dir()?,
            system_root: system_root(),
            home,
        })
    }

    /// A self-contained profile below `home`, for tests.
    pub fn under(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            documents: home.join("Documents"),
            desktop: home.join("Desktop"),
            downloads: home.join("Downloads"),
            roaming: home.join(r"AppData\Roaming"),
            local: home.join(r"AppData\Local"),
            system_root: system_root(),
        }
    }

    fn base(&self, base: Base) -> &Path {
        match base {
            Base::Home => &self.home,
            Base::Documents => &self.documents,
            Base::Desktop => &self.desktop,
            Base::Downloads => &self.downloads,
            Base::Roaming => &self.roaming,
            Base::Local => &self.local,
            Base::System => &self.system_root,
        }
    }
}

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

#[derive(Debug, Clone, Copy)]
enum Base {
    Home,
    Documents,
    Desktop,
    Downloads,
    Roaming,
    Local,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Personal,
    Browsers,
    Development,
    Office,
    Security,
}

#[derive(Debug)]
pub struct Preset {
    pub id: &'static str,
    /// Shown to the user and used as the folder name inside the archive.
    pub label: &'static str,
    pub category: Category,
    base: Base,
    pattern: &'static str,
}

impl Preset {
    pub fn location(&self, locations: &Locations) -> PathBuf {
        let base = locations.base(self.base);
        if self.pattern.is_empty() { base.to_path_buf() } else { base.join(self.pattern) }
    }

    /// The existing paths this preset covers, each with its place in the archive.
    pub fn resolve(&self, locations: &Locations) -> Vec<(PathBuf, String)> {
        let base = locations.base(self.base);
        // Wildcard matches keep their path from the first wildcard on, so that
        // several versions of an application stay apart in the archive.
        let fixed: PathBuf = self
            .pattern
            .split('\\')
            .take_while(|s| !s.contains(['*', '?']))
            .fold(base.to_path_buf(), |dir, s| if s.is_empty() { dir } else { dir.join(s) });
        paths::expand(base, self.pattern)
            .into_iter()
            .map(|path| {
                let tail = match path.strip_prefix(&fixed) {
                    Ok(rest) if rest.as_os_str().is_empty() => {
                        if path.is_file() {
                            path.file_name().map(PathBuf::from)
                        } else {
                            None
                        }
                    }
                    Ok(rest) => Some(rest.to_path_buf()),
                    Err(_) => None,
                };
                let root = match tail {
                    Some(tail) => {
                        format!("{}/{}", self.label, tail.to_string_lossy().replace('\\', "/"))
                    }
                    None => self.label.to_owned(),
                };
                (path, root)
            })
            .collect()
    }
}

const fn preset(
    id: &'static str,
    label: &'static str,
    category: Category,
    base: Base,
    pattern: &'static str,
) -> Preset {
    Preset { id, label, category, base, pattern }
}

pub static PRESETS: &[Preset] = {
    use Base::*;
    use Category::*;
    &[
        preset("documents", "Documents", Personal, Documents, ""),
        preset("desktop", "Bureau", Personal, Desktop, ""),
        preset("downloads", "Téléchargements", Personal, Downloads, ""),
        preset("favorites", "Favoris Windows", Personal, Home, "Favorites"),
        preset("recent", "Fichiers récents", Personal, Roaming, r"Microsoft\Windows\Recent"),
        preset("firefox", "Firefox", Browsers, Roaming, r"Mozilla\Firefox\Profiles"),
        preset("chrome", "Chrome", Browsers, Local, r"Google\Chrome\User Data"),
        preset("vscode", "VS Code", Development, Roaming, "Code"),
        preset("pycharm-config", "PyCharm (réglages)", Development, Roaming, r"JetBrains\PyCharm*"),
        preset(
            "pycharm-local",
            "PyCharm (historique et cache)",
            Development,
            Local,
            r"JetBrains\PyCharm*",
        ),
        preset("git", "Configuration Git", Development, Home, ".gitconfig"),
        preset("notepadpp", "Notepad++", Development, Roaming, "Notepad++"),
        preset("putty", "PuTTY", Development, Roaming, "PuTTY"),
        preset(
            "powershell-history",
            "Historique PowerShell",
            Development,
            Roaming,
            r"Microsoft\Windows\PowerShell\PSReadLine",
        ),
        preset("obsidian", "Obsidian (réglages)", Office, Roaming, "obsidian"),
        preset("onenote", "OneNote", Office, Documents, "OneNote Notebooks"),
        preset(
            "sticky-notes",
            "Pense-bêtes",
            Office,
            Local,
            r"Packages\Microsoft.MicrosoftStickyNotes_*\LocalState",
        ),
        preset("outlook-documents", "Outlook (Documents)", Office, Documents, "Outlook Files"),
        preset("outlook-local", "Outlook (données locales)", Office, Local, r"Microsoft\Outlook"),
        preset("excel-recovery", "Excel (récupération)", Office, Local, r"Microsoft\Excel"),
        preset("word-recovery", "Word (récupération)", Office, Local, r"Microsoft\Word"),
        preset("keepass-documents", "KeePass (Documents)", Security, Documents, "*.kdbx"),
        preset("keepass-desktop", "KeePass (Bureau)", Security, Desktop, "*.kdbx"),
        preset("hosts", "Fichier hosts", Security, System, r"System32\drivers\etc\hosts"),
    ]
};

pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}
