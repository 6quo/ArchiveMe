//! A throwaway user profile, and backups of it.

// Each test file compiles its own copy and uses only part of it.
#![allow(dead_code)]

use archiveme_core::{
    archive::{self, Level, Report},
    catalog::Locations,
    plan::{self, Plan, Selection},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use tempfile::TempDir;

pub struct Profile {
    pub dir: TempDir,
    pub locations: Locations,
    pub out: PathBuf,
}

impl Profile {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let locations = Locations::under(&dir.path().join("home"));
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        Self { dir, locations, out }
    }

    pub fn file(&self, path: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.locations.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    pub fn plan(&self, selection: &Selection) -> Plan {
        plan::build(selection, &self.locations, &self.out, &AtomicBool::new(false)).unwrap()
    }

    pub fn back_up(&self, selection: &Selection) -> Report {
        self.back_up_at(selection, Level::Normal)
    }

    pub fn back_up_at(&self, selection: &Selection, level: Level) -> Report {
        archive::create(
            self.plan(selection),
            &self.out,
            "test",
            level,
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap()
    }
}

pub fn presets(ids: &[&str]) -> Selection {
    Selection { presets: ids.iter().map(|s| s.to_string()).collect(), ..Selection::default() }
}

pub fn folders(paths: &[&Path]) -> Selection {
    Selection { folders: paths.iter().map(|p| p.to_path_buf()).collect(), ..Selection::default() }
}
