//! Turns a selection into the exact list of files to archive.

use crate::{
    archive::is_archiveme_archive,
    catalog::{self, Locations},
    extract::TEMPORARY,
    issue::Issue,
    paths::{is_within, relative_to, wildcard_match},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};
use walkdir::WalkDir;

/// What the user asked to back up.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Selection {
    pub presets: Vec<String>,
    pub folders: Vec<PathBuf>,
    /// File or folder names to leave out, with `*` and `?`.
    pub exclusions: Vec<String>,
}

/// What an item is, so that it can find its place on another computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Item {
    Preset(&'static str),
    Folder {
        path: PathBuf,
        /// Its path inside the person's profile, when it is there: the profile
        /// is elsewhere on another computer.
        in_profile: Option<PathBuf>,
    },
}

/// One path of an item. A preset has several when its application does.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// Index in [`Plan::items`].
    pub item: usize,
    pub original_path: PathBuf,
    /// Where it lives in the archive, `/`-separated.
    pub archive_path: String,
}

#[derive(Debug, Clone)]
pub struct PlannedFile {
    /// Index in [`Plan::items`].
    pub item: usize,
    pub path: PathBuf,
    pub archive_path: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub items: Vec<Item>,
    pub sources: Vec<Source>,
    pub files: Vec<PlannedFile>,
    pub empty_dirs: Vec<String>,
    pub bytes: u64,
    pub issues: Vec<Issue>,
    /// Entries left out by the user's exclusions, for each of the items.
    pub excluded: Vec<u64>,
    /// Earlier ArchiveMe backups left out so that backups do not nest.
    pub previous_backups: u64,
    /// See [`Locations::origin`].
    pub origin: Option<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("cancelled")]
pub struct Cancelled;

/// Resolves the selection without touching file contents. Sources contained in
/// another selected source are folded into it: nothing is stored twice.
pub fn resolve(selection: &Selection, locations: &Locations) -> (Vec<Item>, Vec<Source>) {
    let mut candidates: Vec<(Item, PathBuf, String)> = selection
        .presets
        .iter()
        .filter_map(|id| catalog::find(id))
        .flat_map(|p| {
            p.resolve(locations).into_iter().map(|(path, root)| (Item::Preset(p.id), path, root))
        })
        .collect();

    let mut taken: HashSet<String> = candidates
        .iter()
        .filter_map(|(_, _, root)| root.split('/').next())
        .map(str::to_lowercase)
        .collect();
    taken.insert(crate::archive::MANIFEST.to_owned());
    for folder in &selection.folders {
        let name = folder.file_name().map_or_else(
            || folder.to_string_lossy().replace([':', '\\', '/'], ""),
            |n| n.to_string_lossy().into_owned(),
        );
        let mut unique = name.clone();
        let mut n = 2;
        while !taken.insert(unique.to_lowercase()) {
            unique = format!("{name} ({n})");
            n += 1;
        }
        let item =
            Item::Folder { path: folder.clone(), in_profile: relative_to(folder, &locations.home) };
        candidates.push((item, folder.clone(), unique));
    }

    let (mut items, mut kept) = (Vec::new(), Vec::new());
    for (i, (item, path, archive_path)) in candidates.iter().enumerate() {
        let covered = candidates.iter().enumerate().any(|(j, (_, other, _))| {
            j != i && is_within(path, other) && (j < i || !is_within(other, path))
        });
        if !covered {
            let index = items.iter().position(|i| i == item).unwrap_or_else(|| {
                items.push(item.clone());
                items.len() - 1
            });
            kept.push(Source {
                item: index,
                original_path: path.clone(),
                archive_path: archive_path.clone(),
            });
        }
    }
    (items, kept)
}

/// Walks every source. `destination` is the folder backups are written to.
pub fn build(
    selection: &Selection,
    locations: &Locations,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<Plan, Cancelled> {
    let (items, sources) = resolve(selection, locations);
    let excluded = vec![0; items.len()];
    let origin = locations.origin.clone();
    let mut plan = Plan { items, sources, excluded, origin, ..Plan::default() };
    let excluded =
        |name: &str| selection.exclusions.iter().any(|p| !p.is_empty() && wildcard_match(p, name));

    for source in plan.sources.clone() {
        let mut walker = WalkDir::new(&source.original_path).follow_links(false).into_iter();
        // The last directory entered, until something is found inside it.
        let mut maybe_empty: Option<(usize, String)> = None;
        while let Some(entry) = walker.next() {
            if cancel.load(Ordering::Relaxed) {
                return Err(Cancelled);
            }
            let depth = entry.as_ref().map_or_else(|e| e.depth(), |e| e.depth());
            if let Some((parent_depth, dir)) = maybe_empty.take()
                && depth <= parent_depth
                && entry.is_ok()
            {
                plan.empty_dirs.push(dir);
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    let path = error.path().unwrap_or(&source.original_path).to_path_buf();
                    let io = error
                        .into_io_error()
                        .unwrap_or_else(|| std::io::Error::other("unreadable entry"));
                    plan.issues.push(Issue::from_io(source.item, &path, &io));
                    continue;
                }
            };
            let kind = entry.file_type();
            // Unfinished, and left by a restore that was killed.
            if entry.depth() > 0 && entry.file_name().eq_ignore_ascii_case(TEMPORARY) {
                if kind.is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            }
            if entry.depth() > 0 && excluded(&entry.file_name().to_string_lossy()) {
                plan.excluded[source.item] += 1;
                if kind.is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            }
            let relative =
                entry.path().strip_prefix(&source.original_path).unwrap_or(Path::new(""));
            let archive_path = if relative.as_os_str().is_empty() {
                source.archive_path.clone()
            } else {
                let relative = relative.to_string_lossy().replace('\\', "/");
                format!("{}/{relative}", source.archive_path)
            };

            if kind.is_dir() {
                maybe_empty = Some((entry.depth(), archive_path));
            } else if kind.is_file() {
                if is_previous_backup(entry.path(), destination) {
                    plan.previous_backups += 1;
                    continue;
                }
                match entry.metadata() {
                    Ok(meta) => {
                        plan.bytes += meta.len();
                        plan.files.push(PlannedFile {
                            item: source.item,
                            path: entry.path().to_path_buf(),
                            archive_path,
                            size: meta.len(),
                            modified: meta.modified().ok(),
                        });
                    }
                    Err(error) => {
                        let io = error
                            .into_io_error()
                            .unwrap_or_else(|| std::io::Error::other("unreadable entry"));
                        plan.issues.push(Issue::from_io(source.item, entry.path(), &io));
                    }
                }
            }
            // Links and junctions are not followed: their targets live elsewhere
            // (Windows itself plants inaccessible ones in Documents).
        }
        plan.empty_dirs.extend(maybe_empty.map(|(_, dir)| dir));
    }
    Ok(plan)
}

/// An archive of ours, finished or interrupted, directly in the destination.
fn is_previous_backup(path: &Path, destination: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let interrupted = wildcard_match("*.zip.partial", &name);
    // Names first: this runs for every file, and comparing paths is slower.
    (interrupted || wildcard_match("*.zip", &name))
        && path.parent().is_some_and(|d| is_within(d, destination) && is_within(destination, d))
        && (interrupted || is_archiveme_archive(path))
}
