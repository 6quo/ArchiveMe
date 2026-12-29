//! Preferences remembered between launches, as a small JSON file.

use crate::{archive::Level, plan::Selection};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: Theme,
    pub level: Level,
    /// `None` means the desktop, wherever Windows puts it.
    pub destination: Option<PathBuf>,
    pub selection: Selection,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            level: Level::default(),
            destination: None,
            selection: Selection {
                // ArchiveMe 1 always left these out.
                exclusions: vec!["*ransomguard*".into()],
                ..Selection::default()
            },
        }
    }
}

impl Settings {
    /// Missing or damaged settings fall back to the defaults.
    pub fn load(file: &Path) -> Self {
        fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let temporary = file.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, file)
    }
}
