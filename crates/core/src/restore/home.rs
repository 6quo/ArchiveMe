//! Finds where an item belongs on this computer, for this person.

use super::{ItemRecord, SourceRecord};
use crate::{
    catalog::{self, Kind, Locations},
    destination,
    paths::{self, FolderRejection, is_plain_name, is_within},
};
use serde::Serialize;
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// Why an item can only go to a separate folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Elsewhere {
    /// It belongs to Windows.
    SystemFile,
    /// The archive does not say what it is, or this version does not know it.
    Unknown,
}

/// Why the person has to say where a custom folder goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Unplaced {
    /// Its drive, or the folder it was in, is not on this computer.
    Missing,
    /// It was in a protected location.
    Protected,
}

/// Why an item has no home location to propose.
pub(super) enum Homeless {
    Only(Elsewhere),
    Ask(Unplaced),
}

impl From<Elsewhere> for Homeless {
    fn from(elsewhere: Elsewhere) -> Self {
        Self::Only(elsewhere)
    }
}

/// Where each source of an item belongs.
pub(super) fn find(
    item: &ItemRecord,
    sources: &[&SourceRecord],
    locations: &Locations,
) -> Result<Vec<PathBuf>, Homeless> {
    if sources.is_empty() {
        return Err(Elsewhere::Unknown.into());
    }
    if let Some(id) = &item.preset {
        let preset = catalog::find(id).ok_or(Elsewhere::Unknown)?;
        return match preset.kind {
            Kind::SeparateFolder => Err(Elsewhere::SystemFile.into()),
            Kind::Documents | Kind::Application => sources
                .iter()
                .map(|s| {
                    let covered = preset.covers(&s.original_path);
                    covered.then(|| preset.home(locations, &s.archive_path)).flatten()
                })
                .collect::<Option<_>>()
                .ok_or(Elsewhere::Unknown.into()),
        };
    }
    let folder = item.folder.as_ref().ok_or(Elsewhere::Unknown)?;
    let place = match folder.in_profile.as_deref().filter(|inside| stays_inside(inside)) {
        // Collected again: joining nothing would add a trailing slash.
        Some(inside) => locations.home.join(inside).components().collect(),
        // The folder may be recreated, but not those above it: without them,
        // nothing says that this is where it belongs.
        None if paths::is_on_a_drive(&folder.path)
            && folder.path.parent().unwrap_or(&folder.path).is_dir() =>
        {
            folder.path.clone()
        }
        None => return Err(Homeless::Ask(Unplaced::Missing)),
    };
    match check_place(&place, locations) {
        Ok(()) => Ok(vec![place; sources.len()]),
        Err(FolderRejection::NotAFolder) => Err(Homeless::Ask(Unplaced::Missing)),
        Err(FolderRejection::SystemFolder) => Err(Homeless::Ask(Unplaced::Protected)),
    }
}

/// Whether a path read from an archive only goes down.
fn stays_inside(path: &Path) -> bool {
    path.components().all(
        |part| matches!(part, Component::Normal(name) if name.to_str().is_some_and(is_plain_name)),
    )
}

/// Where a custom folder called `name` goes when `folder` is chosen for it:
/// inside, unless it is that very folder that was chosen.
pub fn place_in(
    folder: &Path,
    name: &str,
    locations: &Locations,
) -> Result<PathBuf, FolderRejection> {
    if !folder.is_dir() {
        return Err(FolderRejection::NotAFolder);
    }
    let name = if is_plain_name(name) { name.to_owned() } else { destination::sanitize_name(name) };
    let same = folder
        .file_name()
        .is_some_and(|chosen| chosen.to_string_lossy().to_lowercase() == name.to_lowercase());
    let place = if same { folder.to_path_buf() } else { folder.join(name) };
    check_place(&place, locations)?;
    Ok(place)
}

/// Refuses protected folders, even when `place` does not exist yet.
pub(super) fn check_place(place: &Path, locations: &Locations) -> Result<(), FolderRejection> {
    let existing = place
        .ancestors()
        .find(|f| f.is_dir())
        .filter(|_| place.is_absolute())
        .ok_or(FolderRejection::NotAFolder)?;
    // Something new may go at the root of the drive that holds Windows, but
    // that root is not a place in itself.
    let new_at_root = existing != place && existing.parent().is_none();
    if !new_at_root {
        paths::check_folder(existing, &locations.system_root)?;
    }
    let real = paths::real(place).map_err(|_| FolderRejection::NotAFolder)?;
    if protected(locations).iter().any(|p| is_within(&real, p)) {
        return Err(FolderRejection::SystemFolder);
    }
    Ok(())
}

/// The protected locations, once links are resolved.
pub(super) fn protected(locations: &Locations) -> Arc<[PathBuf]> {
    locations.protected.iter().map(|p| paths::real(p).unwrap_or_else(|_| p.clone())).collect()
}
