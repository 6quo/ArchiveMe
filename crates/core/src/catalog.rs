//! The presets: well-known folders and application data worth backing up.

use crate::{exchange, origin, paths};
use serde::Serialize;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows_sys::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_CommonStartup, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
            FOLDERID_Startup, FOLDERID_UserProgramFiles, SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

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
    /// Where nothing is ever restored: Windows, programs, automatic startup.
    pub protected: Vec<PathBuf>,
    /// Tells this account on this computer from any other, when known.
    pub origin: Option<String>,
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
            protected: protected(&[&FOLDERID_Startup, &FOLDERID_UserProgramFiles]),
            origin: origin::current(),
            home,
        })
    }

    /// A self-contained profile below `home`, for tests.
    pub fn under(home: &Path) -> Self {
        let mut protected = protected(&[]);
        protected.push(home.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup"));
        Self {
            protected,
            origin: Some(home.to_string_lossy().into_owned()),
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

/// The protected folders everyone shares, and those of the current user.
fn protected(personal: &[&GUID]) -> Vec<PathBuf> {
    let shared = [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_CommonStartup];
    let known = shared.iter().chain(personal).filter_map(|id| known_folder(id));
    std::iter::once(system_root()).chain(known).collect()
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut path = std::ptr::null_mut();
    // SAFETY: `path` receives a NUL-terminated string that is ours to free, as
    // documented, even when the call fails.
    unsafe {
        let ok = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut path) == 0;
        let found = (ok && !path.is_null()).then(|| {
            let length = (0..).take_while(|&i| *path.add(i) != 0).count();
            OsString::from_wide(std::slice::from_raw_parts(path, length)).into()
        });
        CoTaskMemFree(path.cast());
        found
    }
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

/// How an item may be put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Files that stand alone, each restored independently of the others.
    Documents,
    /// Files that only make sense together: replaced or kept as a whole.
    Application,
    /// Never put back in place, only next to it.
    SeparateFolder,
}

#[derive(Debug)]
pub struct Preset {
    /// Written in archives: never change or reuse one.
    pub id: &'static str,
    /// Shown to the user and used as the folder name inside the archive.
    pub label: &'static str,
    pub category: Category,
    pub kind: Kind,
    base: Base,
    pattern: &'static str,
}

impl Preset {
    pub fn location(&self, locations: &Locations) -> PathBuf {
        let base = locations.base(self.base);
        if self.pattern.is_empty() { base.to_path_buf() } else { base.join(self.pattern) }
    }

    /// The folder that holds every match, and the segments from the first
    /// wildcard on.
    fn split(&self, locations: &Locations) -> (PathBuf, Vec<&'static str>) {
        let segments: Vec<_> = self.pattern.split('\\').filter(|s| !s.is_empty()).collect();
        let fixed = segments.iter().take_while(|s| !s.contains(['*', '?'])).count();
        let mut folder = locations.base(self.base).to_path_buf();
        folder.extend(&segments[..fixed]);
        (folder, segments[fixed..].to_vec())
    }

    /// The reverse of [`Self::resolve`]: where something stored under
    /// `archive_path` belongs here. `None` if this preset cannot have stored it.
    pub fn home(&self, locations: &Locations, archive_path: &str) -> Option<PathBuf> {
        let (folder, wildcards) = self.split(locations);
        if wildcards.is_empty() {
            return Some(folder);
        }
        let tail: Vec<_> = archive_path.split('/').skip(1).collect();
        let matches = tail.len() == wildcards.len()
            && tail.iter().all(|name| paths::is_plain_name(name))
            && wildcards.iter().zip(&tail).all(|(w, name)| paths::wildcard_match(w, name));
        matches.then(|| folder.join(tail.iter().collect::<PathBuf>()))
    }

    /// Whether something saved from `original`, maybe by an older version, is
    /// what this preset covers now.
    pub fn covers(&self, original: &Path) -> bool {
        let mut names = original.components().rev().map(|c| c.as_os_str().to_string_lossy());
        let mut segments = self.pattern.rsplit('\\').filter(|s| !s.is_empty());
        segments.all(|s| names.next().is_some_and(|name| paths::wildcard_match(s, &name)))
    }

    /// The existing paths this preset covers, each with its place in the archive.
    pub fn resolve(&self, locations: &Locations) -> Vec<(PathBuf, String)> {
        // Wildcard matches keep their path from the first wildcard on, so that
        // several versions of an application stay apart in the archive.
        let (fixed, _) = self.split(locations);
        paths::expand(locations.base(self.base), self.pattern)
            .into_iter()
            .filter(|path| !exchange::was_replaced(path))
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
    kind: Kind,
    base: Base,
    pattern: &'static str,
) -> Preset {
    Preset { id, label, category, kind, base, pattern }
}

pub static PRESETS: &[Preset] = {
    use Base::*;
    use Category::*;
    &[
        preset("documents", "Documents", Personal, Kind::Documents, Documents, ""),
        preset("desktop", "Bureau", Personal, Kind::Documents, Desktop, ""),
        preset("downloads", "Téléchargements", Personal, Kind::Documents, Downloads, ""),
        preset("favorites", "Favoris Windows", Personal, Kind::Documents, Home, "Favorites"),
        preset(
            "recent",
            "Fichiers récents",
            Personal,
            Kind::Documents,
            Roaming,
            r"Microsoft\Windows\Recent",
        ),
        // Not only its profiles: another file next to them says which one to open.
        preset("firefox", "Firefox", Browsers, Kind::Application, Roaming, r"Mozilla\Firefox"),
        preset("chrome", "Chrome", Browsers, Kind::Application, Local, r"Google\Chrome\User Data"),
        preset("vscode", "VS Code", Development, Kind::Application, Roaming, "Code"),
        preset(
            "pycharm-config",
            "PyCharm (réglages)",
            Development,
            Kind::Application,
            Roaming,
            r"JetBrains\PyCharm*",
        ),
        preset(
            "pycharm-local",
            "PyCharm (historique et cache)",
            Development,
            Kind::Application,
            Local,
            r"JetBrains\PyCharm*",
        ),
        preset("git", "Configuration Git", Development, Kind::Documents, Home, ".gitconfig"),
        preset("notepadpp", "Notepad++", Development, Kind::Application, Roaming, "Notepad++"),
        preset("putty", "PuTTY", Development, Kind::Application, Roaming, "PuTTY"),
        preset(
            "powershell-history",
            "Historique PowerShell",
            Development,
            Kind::Documents,
            Roaming,
            r"Microsoft\Windows\PowerShell\PSReadLine",
        ),
        preset("obsidian", "Obsidian (réglages)", Office, Kind::Application, Roaming, "obsidian"),
        preset("onenote", "OneNote", Office, Kind::Documents, Documents, "OneNote Notebooks"),
        preset(
            "sticky-notes",
            "Pense-bêtes",
            Office,
            Kind::Application,
            Local,
            r"Packages\Microsoft.MicrosoftStickyNotes_*\LocalState",
        ),
        preset(
            "outlook-documents",
            "Outlook (Documents)",
            Office,
            Kind::Documents,
            Documents,
            "Outlook Files",
        ),
        preset(
            "outlook-local",
            "Outlook (données locales)",
            Office,
            Kind::Application,
            Local,
            r"Microsoft\Outlook",
        ),
        preset(
            "excel-recovery",
            "Excel (récupération)",
            Office,
            Kind::Documents,
            Local,
            r"Microsoft\Excel",
        ),
        preset(
            "word-recovery",
            "Word (récupération)",
            Office,
            Kind::Documents,
            Local,
            r"Microsoft\Word",
        ),
        preset(
            "keepass-documents",
            "KeePass (Documents)",
            Security,
            Kind::Documents,
            Documents,
            "*.kdbx",
        ),
        preset("keepass-desktop", "KeePass (Bureau)", Security, Kind::Documents, Desktop, "*.kdbx"),
        preset(
            "hosts",
            "Fichier hosts",
            Security,
            Kind::SeparateFolder,
            System,
            r"System32\drivers\etc\hosts",
        ),
    ]
};

pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}
