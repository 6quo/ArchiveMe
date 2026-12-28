//! Reads archives back. Everything in an archive is untrusted: it may be
//! damaged, or have been made to do harm.

mod analysis;
mod home;

pub use analysis::{
    Analysis, Answer, ApplicationData, Choices, Conflicts, End, Outcome, Presence, Problem, Reason,
    Report, Request, RestoreError, Review, ReviewedItem, analyse, check_separate_folder,
    folder_for,
};
pub use home::{Elsewhere, Unplaced, place_in};

use crate::{
    archive::{MANIFEST, MANIFEST_FORMAT, SIGNATURE, has_default_name},
    catalog::{self, Category, Kind, Locations},
    paths::is_within,
};
use home::Homeless;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufReader, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use zip::{ZipArchive, result::ZipError};

/// What an archive holds, as it says itself.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contents {
    pub path: PathBuf,
    /// Unix time in milliseconds.
    pub created: Option<i64>,
    /// Whether this account on this computer made it, as far as is known. If
    /// not, what Windows encrypted for that account cannot be read here.
    pub same_account: bool,
    pub items: Vec<ArchivedItem>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedItem {
    pub identity: Identity,
    pub label: String,
    /// `None` for custom folders and for presets this version does not know.
    pub category: Option<Category>,
    /// Where it was when it was saved, which may not exist here.
    pub original_path: PathBuf,
    /// Where it belongs here, or else one of the two next fields.
    pub home: Option<PathBuf>,
    /// Why it can only go to a separate folder.
    pub elsewhere: Option<Elsewhere>,
    /// Why a place has to be chosen for it.
    pub unplaced: Option<Unplaced>,
    pub files: u64,
    pub bytes: u64,
    pub unsaved: u64,
    /// Files and folders the person had chosen to leave out.
    pub excluded: u64,
}

/// What an item is, as far as the archive tells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Identity {
    Preset {
        id: String,
    },
    Folder,
    /// Archives from 2.0.0 do not say.
    Unknown,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("cannot read the file: {0}")]
    Unreadable(io::Error),
    #[error("not a readable archive: {0}")]
    Damaged(String),
    #[error("made by ArchiveMe 1, which did not record what it saved")]
    Version1,
    #[error("not made by ArchiveMe")]
    Foreign,
    #[error("made by a newer ArchiveMe")]
    TooRecent,
}

impl From<ZipError> for OpenError {
    fn from(error: ZipError) -> Self {
        match error {
            ZipError::Io(error) => error.into(),
            error => Self::Damaged(error.to_string()),
        }
    }
}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        // Without a system code, it is the content that made no sense.
        match error.raw_os_error() {
            Some(_) => Self::Unreadable(error),
            None => Self::Damaged(error.to_string()),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    created_at: String,
    #[serde(default)]
    origin: Option<String>,
    items: Vec<ItemRecord>,
    sources: Vec<SourceRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldManifest {
    created_at: String,
    sources: Vec<SourceRecord>,
    not_saved: Vec<PathRecord>,
}

#[derive(Default, Deserialize)]
struct ItemRecord {
    preset: Option<String>,
    folder: Option<FolderRecord>,
    files: u64,
    bytes: u64,
    unsaved: u64,
    /// Not recorded at first.
    #[serde(default)]
    excluded: u64,
}

impl ItemRecord {
    /// Whether its files only make sense together.
    fn is_application_data(&self) -> bool {
        let preset = self.preset.as_deref().and_then(catalog::find);
        preset.is_some_and(|preset| preset.kind == Kind::Application)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderRecord {
    path: PathBuf,
    /// Its path below the profile of the person, if it was there.
    in_profile: Option<PathBuf>,
}

#[derive(Deserialize)]
struct PathRecord {
    path: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceRecord {
    #[serde(default)]
    item: usize,
    original_path: PathBuf,
    archive_path: String,
}

/// More than any real manifest, and little enough to hold in memory.
const MANIFEST_LIMIT: u64 = 256 << 20;

type Zip = ZipArchive<BufReader<File>>;

/// Reads what an archive holds, without reading the files it holds.
pub fn open(path: &Path, locations: &Locations) -> Result<Contents, OpenError> {
    let (_, manifest) = read_manifest(path)?;
    let items = manifest
        .items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let sources: Vec<_> = manifest.sources.iter().filter(|s| s.item == index).collect();
            describe(item, &sources, locations)
        })
        .collect();
    let created = chrono::DateTime::parse_from_rfc3339(&manifest.created_at).ok();
    let same_account = manifest.origin.is_some() && manifest.origin == locations.origin;
    Ok(Contents {
        path: path.to_path_buf(),
        created: created.map(|d| d.timestamp_millis()),
        same_account,
        items,
    })
}

fn read_manifest(path: &Path) -> Result<(Zip, Manifest), OpenError> {
    // Nobody may change the archive while it is open: what was checked must be
    // what is restored.
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(OpenError::Unreadable)?;
    let mut zip = ZipArchive::new(BufReader::new(file))?;
    let mut bytes = Vec::new();
    let Some(manifest) = zip.index_for_name(MANIFEST) else {
        return Err(without_manifest(path, &zip));
    };
    zip.by_index(manifest)?.take(MANIFEST_LIMIT).read_to_end(&mut bytes)?;

    let unexpected = |e: serde_json::Error| OpenError::Damaged(e.to_string());
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(unexpected)?;
    // Before anything else: a newer format may look like nothing we know.
    let manifest = match value.get("format").map(serde_json::Value::as_u64) {
        Some(Some(format)) if format > MANIFEST_FORMAT => return Err(OpenError::TooRecent),
        Some(None) => return Err(OpenError::Damaged("the format is not a number".into())),
        Some(_) => serde_json::from_value(value).map_err(unexpected)?,
        None => without_identities(serde_json::from_value(value).map_err(unexpected)?, &mut zip)?,
    };

    Ok((zip, manifest))
}

fn without_manifest(path: &Path, zip: &Zip) -> OpenError {
    if zip.comment() == SIGNATURE.as_bytes() {
        OpenError::Damaged("the manifest is missing".into())
    } else if has_default_name(path) {
        OpenError::Version1
    } else {
        OpenError::Foreign
    }
}

/// ArchiveMe 2.0.0 recorded where things came from, but not what they were. Each
/// item had a folder of its own in the archive, which is enough to list them.
fn without_identities(mut old: OldManifest, zip: &mut Zip) -> Result<Manifest, OpenError> {
    let mut folders: Vec<String> = Vec::new();
    let mut items: Vec<ItemRecord> = Vec::new();
    for source in &mut old.sources {
        let folder = top_folder(&source.archive_path);
        source.item = folders.iter().position(|f| f == folder).unwrap_or_else(|| {
            folders.push(folder.to_owned());
            items.push(ItemRecord::default());
            items.len() - 1
        });
    }
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index)?;
        let name = entry.name()?;
        let item = folders.iter().position(|f| f == top_folder(&name));
        if let Some(item) = item
            && entry.is_file()
        {
            items[item].files += 1;
            items[item].bytes += entry.size();
        }
    }
    for unsaved in &old.not_saved {
        if let Some(source) =
            old.sources.iter().find(|s| is_within(&unsaved.path, &s.original_path))
        {
            items[source.item].unsaved += 1;
        }
    }
    Ok(Manifest { created_at: old.created_at, origin: None, items, sources: old.sources })
}

fn describe(item: ItemRecord, sources: &[&SourceRecord], locations: &Locations) -> ArchivedItem {
    let (home, elsewhere, unplaced) = match home::find(&item, sources, locations) {
        Ok(homes) => (Some(common_folder(homes.iter().map(PathBuf::as_path))), None, None),
        Err(Homeless::Only(elsewhere)) => (None, Some(elsewhere), None),
        Err(Homeless::Ask(unplaced)) => (None, None, Some(unplaced)),
    };
    let known = item.preset.as_deref().and_then(catalog::find);
    let stored_as = || sources.first().map_or("", |s| top_folder(&s.archive_path));
    let identity = match (&item.preset, &item.folder) {
        (Some(id), _) => Identity::Preset { id: id.clone() },
        (None, Some(_)) => Identity::Folder,
        (None, None) => Identity::Unknown,
    };
    let label = match (&item.folder, known) {
        (Some(folder), _) => folder_name(&folder.path),
        (None, Some(preset)) => preset.label.to_owned(),
        (None, None) => stored_as().to_owned(),
    };
    ArchivedItem {
        category: known.map(|preset| preset.category),
        original_path: common_folder(sources.iter().map(|s| s.original_path.as_path())),
        home,
        elsewhere,
        unplaced,
        identity,
        label,
        files: item.files,
        bytes: item.bytes,
        unsaved: item.unsaved,
        excluded: item.excluded,
    }
}

fn top_folder(archive_path: &str) -> &str {
    archive_path.split('/').next().unwrap_or_default()
}

fn folder_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// The only path, or the deepest folder that holds them all.
fn common_folder<'a>(paths: impl Iterator<Item = &'a Path>) -> PathBuf {
    paths
        .map(Path::to_path_buf)
        .reduce(|a, b| {
            let same = a.components().zip(b.components()).take_while(|(x, y)| x == y);
            same.map(|(x, _)| x).collect()
        })
        .unwrap_or_default()
}
