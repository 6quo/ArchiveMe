//! Restoring in two steps: an analysis, which writes nothing and can be shown,
//! then doing exactly what it says.

use super::{
    Manifest, OpenError, SourceRecord, Zip, common_folder,
    home::{self, Elsewhere, Homeless, check_place, protected},
    read_manifest, top_folder,
};
use crate::{
    archive::{self, Found, Phase, Progress, Reporter},
    catalog::Locations,
    destination::{self, Disk},
    exchange::{self, Current, Old, Staging},
    extract::{self, Failure, Incoming, Stamp, Tree},
    paths::{self, FolderRejection, is_within},
    recycle::RecycleBin,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    io,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime},
};

pub struct Request<'a> {
    pub archive: &'a Path,
    /// Indexes in [`super::Contents::items`].
    pub items: &'a [usize],
    /// Whether items go to their home location when they can.
    pub in_place: bool,
    /// Home locations chosen for custom folders, by index of the item, instead
    /// of those proposed.
    pub places: &'a HashMap<usize, PathBuf>,
    /// Where the others go, each in a folder of its own. Created if needed, and
    /// ignored when there are none.
    pub folder: &'a Path,
    pub locations: &'a Locations,
    /// Tells the disk of a path; see [`destination::disk`].
    pub disk: &'a dyn Fn(&Path) -> Option<Disk>,
    /// Where replaced files would go.
    pub bin: &'a dyn RecycleBin,
}

/// What to do with files already there with another content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Conflicts {
    Keep,
    Replace,
    /// Put the file of the archive next to the other, under a name of its own.
    KeepBoth,
}

/// What the person decided about a [`Review`].
#[derive(Debug, Clone)]
pub struct Choices {
    /// For all files that stand alone.
    pub conflicts: Conflicts,
    /// Application data to replace, by index in [`Review::applications`]. The
    /// rest is kept.
    pub replace: HashSet<usize>,
}

impl From<Conflicts> for Choices {
    fn from(conflicts: Conflicts) -> Self {
        Self { conflicts, replace: HashSet::new() }
    }
}

/// What to do about data that cannot be replaced because its application is
/// open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    Retry,
    /// Leave the data as it is, and go on with the rest.
    Skip,
}

#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    #[error("cancelled")]
    Cancelled,
    #[error("nothing to restore")]
    Empty,
    #[error(transparent)]
    Archive(#[from] OpenError),
    #[error("item {item} needs a place")]
    Undecided { item: usize },
    #[error("the separate folder cannot be used: {0}")]
    Folder(FolderRejection),
    #[error("item {item} cannot go to its place: {reason}")]
    Place { item: usize, reason: FolderRejection },
    #[error("items {} and {} would share a place", items[0], items[1])]
    Overlap { items: [usize; 2] },
    #[error("{needed} bytes are needed on {} and {free} are free", disk.display())]
    NoSpace { disk: PathBuf, needed: u64, free: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum End {
    Completed,
    Cancelled,
    DiskFull,
    /// The disk that holds the archive went away.
    ArchiveLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// What the archive holds is not what was put in it.
    Damaged,
    /// Its name could reach outside the folder, or means something to Windows.
    UnsafeName,
    /// It would go to Windows, a program or automatic startup.
    Protected,
    /// Something that is not this file already has its name.
    Taken,
    /// The file on the computer appeared, changed or went since the analysis.
    Changed,
    /// A link stands in the way: following it would leave the folder.
    Link,
    Locked,
    AccessDenied,
    /// The Recycle Bin did not take the file to replace, which is still there.
    NotRecycled,
    /// The file to replace is in the Recycle Bin, but its place was taken.
    InBin,
    /// The application is open: its data cannot be replaced.
    Open,
    /// The data to replace could not come back to its place. It is in the folder
    /// told by the detail.
    Aside,
    /// The new data is in place, but the old one could not leave. It is in the
    /// folder told by the detail.
    OldAside,
    Write,
}

/// A file that was not restored.
#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    /// Its path in the archive.
    pub path: String,
    pub reason: Reason,
    pub detail: String,
}

/// What a restore would do.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub items: Vec<ReviewedItem>,
    /// Files that will be restored.
    pub absent: u64,
    pub absent_bytes: u64,
    /// Missing folders without files, which will be created.
    pub folders: u64,
    /// Files already there with the same content.
    pub identical: u64,
    /// Files already there with another content, by path in the archive.
    pub different: Vec<String>,
    /// Those that the Recycle Bin would not take: replacing them is final.
    pub unrecyclable: Vec<String>,
    /// How much replacing the different files would write.
    pub replace_bytes: u64,
    /// How much keeping both would write.
    pub copy_bytes: u64,
    /// Different files of which the archive's version is already next to them.
    pub copied: u64,
    /// Data to restore as a whole, one for each version of an application.
    pub applications: Vec<ApplicationData>,
    /// Files that cannot be restored.
    pub problems: Vec<Problem>,
}

/// Files that only make sense together, so that they are all replaced or all
/// left alone.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationData {
    /// Index in [`super::Contents::items`].
    pub item: usize,
    pub place: PathBuf,
    pub state: Presence,
    /// What the archive can restore.
    pub files: u64,
    pub bytes: u64,
    /// Files of the archive that cannot be restored.
    pub damaged: u64,
    /// What is there now.
    pub current_files: u64,
    pub current_bytes: u64,
    /// Whether the Recycle Bin would take it. If not, replacing is final.
    pub recyclable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence {
    Absent,
    /// It is the same as in the archive.
    Identical,
    Different,
}

impl ApplicationData {
    /// Whether a restore writes it. Nothing is never put in the place of
    /// something.
    fn is_written(&self, index: usize, choices: &Choices) -> bool {
        match self.state {
            Presence::Absent => self.files > 0,
            Presence::Identical => false,
            Presence::Different => self.files > 0 && choices.replace.contains(&index),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedItem {
    /// Index in [`super::Contents::items`].
    pub item: usize,
    pub place: PathBuf,
    /// Why it does not go to its home location, although that was asked.
    pub elsewhere: Option<Elsewhere>,
    pub absent: u64,
    pub identical: u64,
    pub different: u64,
    pub problems: u64,
}

/// What became of application data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// There was none.
    Restored,
    Replaced,
    /// Replaced, and the old one was deleted for good, as announced.
    Erased,
    /// Replaced; a problem says where the old one had to stay.
    SetAside,
    Kept,
    Identical,
    /// Left as it was; a problem says why.
    Failed,
    /// Left as it was, because the restore ended before.
    NotReached,
}

/// What a restore did. Every absent file is in place only when `end` is
/// `Completed` and `problems` is empty.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub end: End,
    pub restored: u64,
    pub restored_bytes: u64,
    /// Files left alone because they were already there with the same content.
    pub identical: u64,
    /// Files left alone although their content is not that of the archive.
    pub different: u64,
    /// Files replaced by those of the archive.
    pub replaced: u64,
    /// Those of them that did not go to the Recycle Bin.
    pub erased: u64,
    /// Files that are there in both versions.
    pub kept_twice: u64,
    /// In the order of [`Review::applications`].
    pub applications: Vec<Outcome>,
    /// Files not reached before the end.
    pub remaining: u64,
    /// Everything that was not restored, including what the analysis had found.
    pub problems: Vec<Problem>,
    pub seconds: f64,
}

/// The folder proposed inside `parent`. Its name depends only on the archive, so
/// that running again finds what is already restored.
pub fn folder_for(archive: &Path, parent: &Path) -> PathBuf {
    let name = archive.file_stem().unwrap_or_default().to_string_lossy();
    parent.join(format!("Restauration {}", destination::sanitize_name(&name)))
}

/// Refuses protected folders, even when `folder` does not exist yet.
pub fn check_separate_folder(folder: &Path, locations: &Locations) -> Result<(), FolderRejection> {
    let existing = folder.ancestors().find(|f| f.is_dir()).ok_or(FolderRejection::NotAFolder)?;
    paths::check_folder(existing, &locations.system_root)?;
    let real = paths::real(folder).map_err(|_| FolderRejection::NotAFolder)?;
    if protected(locations).iter().any(|p| is_within(&real, p)) {
        return Err(FolderRejection::SystemFolder);
    }
    Ok(())
}

/// Everything decided about a restore. Keeps the archive open, so that nobody
/// can change it before it is carried out.
pub struct Analysis {
    zip: Zip,
    trees: Vec<Tree>,
    entries: Vec<Entry>,
    /// In the order of [`Review::applications`].
    wholes: Vec<Whole>,
    /// Those of the review that are not about application data.
    problems: Vec<Problem>,
    review: Review,
}

/// A file that is there now, and what it looked like.
type Existing = (PathBuf, Stamp);

/// Application data to put in place at once.
struct Whole {
    /// Index in [`Analysis::trees`] of the folder it is in, and its name there.
    tree: usize,
    folder: String,
    /// Its path in the archive.
    name: String,
    entries: Vec<Entry>,
    problems: Vec<Problem>,
    /// Something here is not as in the archive.
    differs: bool,
}

struct Entry {
    index: usize,
    /// Its path in the archive.
    name: String,
    size: u64,
    modified: Option<SystemTime>,
    /// Index in [`Review::items`].
    item: usize,
    /// Index in [`Analysis::wholes`].
    whole: Option<usize>,
    /// Index in [`Analysis::trees`], and where it goes from there.
    tree: usize,
    path: Vec<String>,
    step: Step,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    CreateFolder,
    Write,
    /// The file that is there, seen as `was`, is the same.
    Keep {
        was: Stamp,
    },
    Conflict(Conflict),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Conflict {
    /// The file that is there.
    was: Stamp,
    recyclable: bool,
    /// Where the archive's version goes to keep both, and that version when it
    /// is already there.
    copy: Vec<String>,
    copied: Option<Stamp>,
}

impl Entry {
    fn writes(&self, conflicts: Conflicts) -> bool {
        match (&self.step, conflicts) {
            (Step::Write, _) | (Step::Conflict(_), Conflicts::Replace) => true,
            (Step::Conflict(conflict), Conflicts::KeepBoth) => conflict.copied.is_none(),
            _ => false,
        }
    }
}

/// Where the content of a source goes.
struct Source<'a> {
    /// Index in [`Review::items`].
    item: usize,
    target: &'a Path,
    /// Index in [`Analysis::wholes`], if its files only make sense together.
    whole: Option<usize>,
}

/// Compares items with what the computer has, reading them in full so that
/// damage is known too. Writes nothing.
pub fn analyse(
    request: &Request,
    cancel: &AtomicBool,
    notify: &(dyn Fn(Progress) + Sync),
) -> Result<Analysis, RestoreError> {
    let (mut zip, manifest) = read_manifest(request.archive)?;
    let mut review = Review::default();
    let (placed, targets) = place_items(&manifest, request, &mut review)?;
    let mut trees =
        Trees { known: HashMap::new(), all: Vec::new(), protected: protected(request.locations) };
    let mut wholes = Vec::new();
    let mut sources = HashMap::new();
    for (&(item, source), target) in placed.iter().zip(&targets) {
        let index = review.items[item].item;
        let is_whole = review.items[item].elsewhere.is_none()
            && request.in_place
            && manifest.items[index].is_application_data();
        let whole = is_whole
            .then(|| Whole::look(index, source, target, &mut trees, request, &mut review, cancel))
            .transpose()?
            .map(|whole| {
                wholes.push(whole);
                wholes.len() - 1
            });
        sources.insert(source.archive_path.as_str(), Source { item, target, whole });
    }

    let mut entries = Vec::new();
    let mut existing = HashMap::new();
    let mut seen = HashSet::new();
    let mut found_any = false;
    for index in 0..zip.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(RestoreError::Cancelled);
        }
        let entry = zip.by_index_raw(index).map_err(OpenError::from)?;
        let raw = String::from_utf8_lossy(entry.name_raw());
        let name = raw.strip_suffix('/').unwrap_or(&raw).to_owned();
        let Some((source, rest)) = source_of(&name, &sources) else { continue };
        found_any = true;
        let is_folder = entry.is_dir();
        if let Some(position) = source.whole {
            let whole: &mut Whole = &mut wholes[position];
            let tree = &mut trees.all[whole.tree];
            match whole.compare(tree, rest, is_folder, &mut seen) {
                Ok((path, found)) => {
                    let step = match found {
                        _ if is_folder => Step::CreateFolder,
                        None => Step::Write,
                        Some((file, was)) => {
                            existing.insert(index, (file, was.size));
                            Step::Keep { was }
                        }
                    };
                    entries.push(Entry {
                        index,
                        size: if is_folder { 0 } else { entry.size() },
                        modified: entry.last_modified().and_then(modification_time),
                        item: source.item,
                        whole: Some(position),
                        name,
                        tree: whole.tree,
                        path,
                        step,
                    });
                }
                Err(failure) => whole.problems.push(failure.about(name)),
            }
            continue;
        }
        let decided = locate(source.target, rest, is_folder).and_then(|(root, path)| {
            let tree = trees.open(&root)?;
            let step = if is_folder {
                (!trees.all[tree].has_folder(&path)?).then_some(Step::CreateFolder)
            } else {
                // Windows sees names that differ by case as the same one.
                let place = trees.all[tree].root().join(path.join("\\"));
                if !seen.insert(place.to_string_lossy().to_lowercase()) {
                    return Err(Failure::Problem(Reason::Taken, String::new()));
                }
                Some(match trees.all[tree].look(&path)? {
                    None => Step::Write,
                    Some((file, was)) => {
                        existing.insert(index, (file, was.size));
                        Step::Keep { was }
                    }
                })
            };
            Ok((tree, path, step))
        });
        match decided {
            Ok((tree, path, Some(step))) => entries.push(Entry {
                index,
                size: if is_folder { 0 } else { entry.size() },
                modified: entry.last_modified().and_then(modification_time),
                item: source.item,
                whole: None,
                name,
                tree,
                path,
                step,
            }),
            Ok((_, _, None)) => {}
            Err(failure) => review.refuse(source.item, name, failure),
        }
    }
    if !found_any {
        return Err(RestoreError::Empty);
    }
    let trees = trees.all;
    // Known already, before anything long.
    let missing = entries.iter().filter(|e| {
        let has_data = |whole: usize| review.applications[whole].state != Presence::Absent;
        e.step == Step::Write && !e.whole.is_some_and(has_data)
    });
    check_room(missing.map(|e| (e.tree, e.size)), &trees, request.disk)?;

    let files: Vec<&Entry> = entries.iter().filter(|e| e.step != Step::CreateFolder).collect();
    // Sizes are only claims at this point: absurd ones must not wrap around.
    let total = files.iter().fold(0u64, |sum, e| sum.saturating_add(e.size));
    let reporter = Reporter::new(notify, Phase::Verifying, total, files.len() as u64);
    let sizes: HashMap<usize, u64> = files.iter().map(|e| (e.index, e.size)).collect();
    let results = Mutex::new(HashMap::new());
    archive::read_back(
        request.archive,
        &files.iter().map(|e| e.index).collect::<Vec<_>>(),
        &reporter,
        cancel,
        // Files of different sizes need no comparison.
        &|index| {
            let (file, size) = existing.get(&index)?;
            (sizes.get(&index) == Some(size)).then(|| file.clone())
        },
        &|index, found| {
            results.lock().unwrap().insert(index, found);
            ControlFlow::Continue(())
        },
    )
    .map_err(OpenError::from)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(RestoreError::Cancelled);
    }

    let mut results = results.into_inner().unwrap();
    entries.retain_mut(|entry| {
        let failure = match (results.remove(&entry.index), &entry.step) {
            (Some(Found::Damaged(detail)), _) => Failure::Problem(Reason::Damaged, detail),
            (Some(Found::Compared(Ok(true))), _) if entry.whole.is_some() => return true,
            // Different, or held by the application, which comes to the same.
            (_, Step::Keep { .. }) if entry.whole.is_some() => {
                entry.step = Step::Write;
                return true;
            }
            (Some(Found::Compared(Err(error))), _) => error.into(),
            (Some(Found::Compared(Ok(true))), _) => return true,
            (_, Step::Keep { was }) => {
                let recyclable = existing
                    .get(&entry.index)
                    .is_some_and(|(file, size)| request.bin.takes(file, *size));
                let was = was.clone();
                entry.step =
                    Step::Conflict(Conflict { was, recyclable, copy: Vec::new(), copied: None });
                return true;
            }
            _ => return true,
        };
        let name = std::mem::take(&mut entry.name);
        match entry.whole {
            Some(whole) => wholes[whole].problems.push(failure.about(name)),
            None => review.refuse(entry.item, name, failure),
        }
        false
    });
    let mut alone = Vec::new();
    for entry in entries {
        match entry.whole {
            Some(whole) => wholes[whole].entries.push(entry),
            None => alone.push(entry),
        }
    }
    let problems = review.problems.clone();
    for (position, whole) in wholes.iter().enumerate() {
        review.count_whole(position, whole);
    }
    let date = chrono::DateTime::parse_from_rfc3339(&manifest.created_at).ok();
    let label = date.map_or("archive".into(), |d| format!("archive du {}", d.format("%Y-%m-%d")));
    let mut analysis = Analysis { zip, trees, entries: alone, wholes, problems, review };
    analysis.place_copies(request.archive, &label, &mut seen, cancel, notify)?;
    for entry in &analysis.entries {
        analysis.review.count(entry);
    }
    Ok(analysis)
}

/// The name of the copy made to keep both, with a number from the second on.
fn copy_name(name: &str, label: &str, number: usize) -> String {
    let split = name.rfind('.').filter(|&at| at > 0).unwrap_or(name.len());
    let (stem, extension) = name.split_at(split);
    match number {
        1 => format!("{stem} ({label}){extension}"),
        _ => format!("{stem} ({label}) ({number}){extension}"),
    }
}

/// More copies of one file than anyone has.
const MAX_COPIES: usize = 1000;

type Placed<'a> = (Vec<(usize, &'a SourceRecord)>, Vec<PathBuf>);

/// Decides where each chosen item goes. Returns its sources, each with the index
/// of the item in the review, and their targets.
fn place_items<'a>(
    manifest: &'a Manifest,
    request: &Request,
    review: &mut Review,
) -> Result<Placed<'a>, RestoreError> {
    let (mut placed, mut targets) = (Vec::new(), Vec::new());
    for (index, item) in manifest.items.iter().enumerate() {
        if !request.items.contains(&index) {
            continue;
        }
        let sources: Vec<_> = manifest.sources.iter().filter(|s| s.item == index).collect();
        let chosen = request.places.get(&index).filter(|_| item.folder.is_some());
        let home = request.in_place.then(|| match chosen {
            Some(place) => Ok(vec![place.clone(); sources.len()]),
            None => home::find(item, &sources, request.locations),
        });
        let mut reviewed = ReviewedItem { item: index, ..ReviewedItem::default() };
        match home {
            Some(Err(Homeless::Ask(_))) => return Err(RestoreError::Undecided { item: index }),
            Some(Ok(homes)) => {
                if let Some(place) = chosen {
                    check_place(place, request.locations)
                        .map_err(|reason| RestoreError::Place { item: index, reason })?;
                }
                reviewed.place = common_folder(homes.iter().map(PathBuf::as_path));
                targets.extend(homes);
            }
            None | Some(Err(Homeless::Only(_))) => {
                check_separate_folder(request.folder, request.locations)
                    .map_err(RestoreError::Folder)?;
                if let Some(Err(Homeless::Only(elsewhere))) = home {
                    reviewed.elsewhere = Some(elsewhere);
                }
                // An unsafe name makes every file below it unsafe as well: an
                // empty target stands for that.
                let within = |path: &str| {
                    let names = extract::safe_path(path)?;
                    Some(request.folder.join(names.iter().collect::<PathBuf>()))
                };
                let top = sources.first().and_then(|s| within(top_folder(&s.archive_path)));
                reviewed.place = top.unwrap_or_else(|| request.folder.to_path_buf());
                targets.extend(sources.iter().map(|s| within(&s.archive_path).unwrap_or_default()));
            }
        }
        placed.extend(sources.iter().map(|s| (review.items.len(), *s)));
        review.items.push(reviewed);
    }
    if request.in_place {
        check_apart(&placed, &targets, review)?;
    }
    Ok((placed, targets))
}

/// Refuses items that would mix: each file must belong to one of them.
fn check_apart(
    placed: &[(usize, &SourceRecord)],
    targets: &[PathBuf],
    review: &Review,
) -> Result<(), RestoreError> {
    let real = |target: &PathBuf| paths::real(target).unwrap_or_else(|_| target.clone());
    let places: Vec<_> = placed
        .iter()
        .zip(targets)
        .filter(|(_, target)| !target.as_os_str().is_empty())
        .map(|((item, _), target)| (review.items[*item].item, real(target)))
        .collect();
    for (position, (first, a)) in places.iter().enumerate() {
        for (second, b) in &places[position + 1..] {
            if first != second && (is_within(a, b) || is_within(b, a)) {
                return Err(RestoreError::Overlap { items: [*first, *second] });
            }
        }
    }
    Ok(())
}

/// The source an entry belongs to, and its path from there.
fn source_of<'a, 'n>(
    name: &'n str,
    sources: &'a HashMap<&str, Source>,
) -> Option<(&'a Source<'a>, &'n str)> {
    // Some programs write the wrong slash. It is refused later, but it must not
    // make the file go unnoticed.
    let plain = name.replace('\\', "/");
    let mut ends = plain.match_indices('/').map(|(at, _)| at).chain([plain.len()]);
    let end = ends.rfind(|&end| sources.contains_key(&plain[..end]))?;
    Some((&sources[&plain[..end]], name[end..].get(1..).unwrap_or_default()))
}

/// Splits a place into a folder to trust and names to check below it. The place
/// of a source that is a file is its last name, not a folder.
fn locate(target: &Path, rest: &str, is_folder: bool) -> Result<(PathBuf, Vec<String>), Failure> {
    let unsafe_name = || Failure::Problem(Reason::UnsafeName, String::new());
    if target.as_os_str().is_empty() {
        return Err(unsafe_name());
    }
    if !rest.is_empty() {
        return Ok((target.to_path_buf(), extract::safe_path(rest).ok_or_else(unsafe_name)?));
    }
    if is_folder {
        return Ok((target.to_path_buf(), Vec::new()));
    }
    let name = target.file_name().ok_or_else(unsafe_name)?.to_string_lossy();
    let folder = target.parent().ok_or_else(unsafe_name)?;
    Ok((folder.to_path_buf(), extract::safe_path(&name).ok_or_else(unsafe_name)?))
}

/// One tree for each folder things go to.
struct Trees {
    known: HashMap<PathBuf, usize>,
    all: Vec<Tree>,
    protected: Arc<[PathBuf]>,
}

impl Trees {
    fn open(&mut self, root: &Path) -> io::Result<usize> {
        if let Some(&known) = self.known.get(root) {
            return Ok(known);
        }
        self.all.push(Tree::new(root, self.protected.clone())?);
        self.known.insert(root.to_path_buf(), self.all.len() - 1);
        Ok(self.all.len() - 1)
    }
}

/// Each disk must have room for all that goes there. `amounts` are bytes, each
/// with the index of the tree they go to.
fn check_room(
    amounts: impl Iterator<Item = (usize, u64)>,
    trees: &[Tree],
    disk: &dyn Fn(&Path) -> Option<Disk>,
) -> Result<(), RestoreError> {
    let disks: Vec<_> = trees.iter().map(|tree| disk(tree.root())).collect();
    let mut needs: BTreeMap<&Path, (u64, u64)> = BTreeMap::new();
    for (tree, bytes) in amounts {
        // Some disks do not say how much room they have.
        if let Some(Disk { root, free }) = &disks[tree] {
            let (needed, _) = needs.entry(root).or_insert((0, *free));
            *needed = needed.saturating_add(bytes);
        }
    }
    match needs.into_iter().find(|(_, (needed, free))| needed > free) {
        Some((disk, (needed, free))) => {
            Err(RestoreError::NoSpace { disk: disk.to_path_buf(), needed, free })
        }
        None => Ok(()),
    }
}

impl Failure {
    fn about(self, path: String) -> Problem {
        let (reason, detail) = self.into_problem();
        Problem { path, reason, detail }
    }
}

impl Whole {
    /// Looks at the data an application has now, and adds it to the review.
    fn look(
        item: usize,
        source: &SourceRecord,
        target: &Path,
        trees: &mut Trees,
        request: &Request,
        review: &mut Review,
        cancel: &AtomicBool,
    ) -> Result<Self, RestoreError> {
        // When its place is a link, what moves is the folder it leads to.
        let place = paths::real(target).unwrap_or_else(|_| target.to_path_buf());
        let missing = || RestoreError::Place { item, reason: FolderRejection::NotAFolder };
        let (Some(parent), Some(name)) = (place.parent(), place.file_name()) else {
            return Err(missing());
        };
        let current = Current::measure(&place, cancel);
        if cancel.load(Ordering::Relaxed) {
            return Err(RestoreError::Cancelled);
        }
        let recyclable = current.as_ref().is_none_or(|current| {
            request.bin.takes(&exchange::aside(&place).join(&current.longest), current.bytes)
        });
        review.applications.push(ApplicationData {
            item,
            place: target.to_path_buf(),
            state: if current.is_some() { Presence::Different } else { Presence::Absent },
            files: 0,
            bytes: 0,
            damaged: 0,
            current_files: current.as_ref().map_or(0, |c| c.files),
            current_bytes: current.as_ref().map_or(0, |c| c.bytes),
            recyclable,
        });
        Ok(Self {
            tree: trees.open(parent).map_err(|_| missing())?,
            folder: name.to_string_lossy().into_owned(),
            name: source.archive_path.clone(),
            entries: Vec::new(),
            problems: Vec::new(),
            differs: false,
        })
    }

    /// Finds the file that has the place of an entry now, if any. Only what is
    /// wrong with the archive is an error: what is there now can go.
    fn compare(
        &mut self,
        tree: &mut Tree,
        rest: &str,
        is_folder: bool,
        seen: &mut HashSet<String>,
    ) -> Result<(Vec<String>, Option<Existing>), Failure> {
        let mut path = vec![self.folder.clone()];
        if !rest.is_empty() {
            let below = extract::safe_path(rest);
            path.extend(below.ok_or(Failure::Problem(Reason::UnsafeName, String::new()))?);
        }
        let protected =
            |failure: &Failure| matches!(failure, Failure::Problem(Reason::Protected, _));
        if is_folder {
            match tree.has_folder(&path) {
                Err(failure) if protected(&failure) => return Err(failure),
                found => self.differs |= !matches!(found, Ok(true)),
            }
            return Ok((path, None));
        }
        let place = tree.root().join(path.join("\\"));
        if !seen.insert(place.to_string_lossy().to_lowercase()) {
            return Err(Failure::Problem(Reason::Taken, String::new()));
        }
        match tree.look(&path) {
            Err(failure) if protected(&failure) => Err(failure),
            found => Ok((path, found.ok().flatten())),
        }
    }
}

impl Review {
    /// Settles what is known of application data once it was compared.
    fn count_whole(&mut self, position: usize, whole: &Whole) {
        let data = &mut self.applications[position];
        let files = || whole.entries.iter().filter(|e| e.step != Step::CreateFolder);
        data.files = files().count() as u64;
        data.bytes = files().fold(0, |sum: u64, e| sum.saturating_add(e.size));
        data.damaged = whole.problems.len() as u64;
        let same = files().all(|e| matches!(e.step, Step::Keep { .. }))
            && !whole.differs
            && data.damaged == 0
            && data.current_files == data.files;
        if data.state == Presence::Different && same {
            data.state = Presence::Identical;
        }
        let item = self.items.iter_mut().find(|i| i.item == data.item).expect("it was placed");
        item.problems += data.damaged;
        match data.state {
            Presence::Absent => {
                item.absent += data.files;
                self.absent += data.files;
                self.absent_bytes += data.bytes;
            }
            Presence::Identical => {
                item.identical += data.files;
                self.identical += data.files;
            }
            Presence::Different => {}
        }
        self.problems.extend(whole.problems.iter().cloned());
    }

    fn refuse(&mut self, item: usize, path: String, failure: Failure) {
        let (reason, detail) = failure.into_problem();
        self.items[item].problems += 1;
        self.problems.push(Problem { path, reason, detail });
    }

    fn count(&mut self, entry: &Entry) {
        let item = &mut self.items[entry.item];
        match &entry.step {
            Step::CreateFolder => self.folders += 1,
            Step::Write => {
                item.absent += 1;
                self.absent += 1;
                self.absent_bytes += entry.size;
            }
            Step::Keep { .. } => {
                item.identical += 1;
                self.identical += 1;
            }
            Step::Conflict(conflict) => {
                item.different += 1;
                self.different.push(entry.name.clone());
                self.replace_bytes += entry.size;
                if !conflict.recyclable {
                    self.unrecyclable.push(entry.name.clone());
                }
                match conflict.copied {
                    Some(_) => self.copied += 1,
                    None => self.copy_bytes += entry.size,
                }
            }
        }
    }
}

impl Analysis {
    pub fn review(&self) -> &Review {
        &self.review
    }

    /// Whether each disk has room for what this choice writes.
    pub fn check_space(
        &self,
        choices: &Choices,
        disk: &dyn Fn(&Path) -> Option<Disk>,
    ) -> Result<(), RestoreError> {
        let alone = self.entries.iter().filter(|e| e.writes(choices.conflicts));
        let wholes = self.wholes.iter().zip(&self.review.applications).enumerate();
        // The data it replaces stays on the disk, in the Recycle Bin or until
        // the end.
        let together = wholes
            .filter(|(index, (_, data))| data.is_written(*index, choices))
            .map(|(_, (whole, data))| (whole.tree, data.bytes));
        check_room(alone.map(|e| (e.tree, e.size)).chain(together), &self.trees, disk)
    }

    /// Decides the names of the copies that keeping both would make, and finds
    /// those already made by comparing their content.
    fn place_copies(
        &mut self,
        archive: &Path,
        label: &str,
        seen: &mut HashSet<String>,
        cancel: &AtomicBool,
        notify: &(dyn Fn(Progress) + Sync),
    ) -> Result<(), RestoreError> {
        let is_conflict = |e: &Entry| matches!(e.step, Step::Conflict(_));
        let conflicts = self.entries.iter().enumerate().filter(|(_, e)| is_conflict(e));
        // With the number of the next name to try.
        let mut pending: Vec<_> = conflicts.map(|(position, _)| (position, 1)).collect();
        while !pending.is_empty() {
            let mut to_compare = HashMap::new();
            for (position, mut number) in std::mem::take(&mut pending) {
                let entry = &mut self.entries[position];
                let Step::Conflict(conflict) = &mut entry.step else { continue };
                let tree = &mut self.trees[entry.tree];
                loop {
                    let mut copy = entry.path.clone();
                    let name = copy.last_mut().expect("a file has a name");
                    *name = copy_name(name, label, number);
                    number += 1;
                    let place = tree.root().join(copy.join("\\")).to_string_lossy().to_lowercase();
                    conflict.copy = copy;
                    // It belongs to another file of the archive.
                    if seen.contains(&place) && number < MAX_COPIES {
                        continue;
                    }
                    match tree.look(&conflict.copy) {
                        Ok(Some((file, is))) if is.size == entry.size => {
                            to_compare.insert(entry.index, (position, number, file, is));
                        }
                        Ok(None) => {
                            seen.insert(place);
                        }
                        // Taken by something else. Past the last number, writing
                        // it will fail and be reported.
                        _ if number < MAX_COPIES => continue,
                        _ => {}
                    }
                    break;
                }
            }
            let total = to_compare.values().map(|(_, _, _, is)| is.size).sum();
            let reporter = Reporter::new(notify, Phase::Verifying, total, to_compare.len() as u64);
            let same = Mutex::new(HashSet::new());
            archive::read_back(
                archive,
                &to_compare.keys().copied().collect::<Vec<_>>(),
                &reporter,
                cancel,
                &|index| to_compare.get(&index).map(|(_, _, file, _)| file.clone()),
                &|index, found| {
                    if matches!(found, Found::Compared(Ok(true))) {
                        same.lock().unwrap().insert(index);
                    }
                    ControlFlow::Continue(())
                },
            )
            .map_err(OpenError::from)?;
            if cancel.load(Ordering::Relaxed) {
                return Err(RestoreError::Cancelled);
            }
            let same = same.into_inner().unwrap();
            for (index, (position, number, _, is)) in to_compare {
                match &mut self.entries[position].step {
                    Step::Conflict(conflict) if same.contains(&index) => conflict.copied = Some(is),
                    _ if number < MAX_COPIES => pending.push((position, number)),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Does what the review says and nothing else: a file that appeared or
    /// changed in the meantime is left alone and reported.
    ///
    /// `ask` is called while an application is open, with its index in
    /// [`Review::applications`]. It may wait as long as it takes; once `cancel`
    /// is set, it must return, and its answer does not matter.
    pub fn restore(
        mut self,
        choices: &Choices,
        bin: &dyn RecycleBin,
        cancel: &AtomicBool,
        notify: &(dyn Fn(Progress) + Sync),
        ask: &dyn Fn(usize) -> Answer,
    ) -> Report {
        let started = Instant::now();
        let conflicts = choices.conflicts;
        let written = |index: usize, data: &ApplicationData| data.is_written(index, choices);
        let states = self.review.applications.iter().enumerate();
        let whole_files: u64 = states
            .map(|(index, data)| match data.state {
                _ if written(index, data) => data.files,
                Presence::Identical => data.files,
                _ => 0,
            })
            .sum();
        let whole_bytes = self.review.applications.iter().enumerate();
        let whole_bytes: u64 =
            whole_bytes.filter(|(index, data)| written(*index, data)).map(|(_, d)| d.bytes).sum();
        let files = self.entries.iter().filter(|e| e.step != Step::CreateFolder).count() as u64;
        let mut report = Report {
            end: End::Completed,
            restored: 0,
            restored_bytes: 0,
            identical: 0,
            different: 0,
            replaced: 0,
            erased: 0,
            kept_twice: 0,
            applications: vec![Outcome::NotReached; self.wholes.len()],
            remaining: files + whole_files,
            problems: std::mem::take(&mut self.problems),
            seconds: 0.0,
        };
        let total: u64 =
            self.entries.iter().filter(|e| e.writes(conflicts)).map(|e| e.size).sum::<u64>();
        let reporter =
            Reporter::new(notify, Phase::Restoring, total + whole_bytes, files + whole_files);
        self.trees.iter_mut().for_each(Tree::forget);
        let mut buffer = Vec::new();
        for entry in &self.entries {
            if cancel.load(Ordering::Relaxed) {
                report.end = End::Cancelled;
                break;
            }
            let reported = Cell::new(0);
            let advance = |bytes| {
                reported.set(reported.get() + bytes);
                reporter.advance(bytes, 0, &entry.name);
            };
            let tree = &mut self.trees[entry.tree];
            let zip = &mut self.zip;
            let mut with_content = |then: &mut dyn FnMut(Incoming) -> Result<(), Failure>| {
                entry.read(zip, &mut buffer, cancel, &advance, then)
            };
            let done = match &entry.step {
                Step::CreateFolder => tree.create_folder(&entry.path),
                Step::Keep { was } => tree.unchanged(&entry.path, was).map(|_| ()),
                Step::Write => with_content(&mut |file| tree.write(&entry.path, file)),
                Step::Conflict(Conflict { was, recyclable, copy, copied }) => match conflicts {
                    Conflicts::Keep => tree.unchanged(&entry.path, was).map(|_| ()),
                    Conflicts::Replace => {
                        let bin = recyclable.then_some(bin);
                        with_content(&mut |file| tree.replace(&entry.path, was, bin, file))
                    }
                    Conflicts::KeepBoth => {
                        tree.unchanged(&entry.path, was).and_then(|_| match copied {
                            Some(copied) => tree.unchanged(copy, copied).map(|_| ()),
                            None => with_content(&mut |file| tree.write(copy, file)),
                        })
                    }
                },
            };
            let writes = entry.writes(conflicts);
            match (done, &entry.step) {
                (Err(Failure::Stop(end)), _) => {
                    report.end = end;
                    break;
                }
                (Err(Failure::Problem(reason, detail)), _) => {
                    report.problems.push(Problem { path: entry.name.clone(), reason, detail });
                }
                (Ok(()), step) => {
                    match (step, conflicts) {
                        (Step::CreateFolder, _) => {}
                        (Step::Write, _) => report.restored += 1,
                        (Step::Keep { .. }, _) => report.identical += 1,
                        (Step::Conflict(_), Conflicts::Keep) => report.different += 1,
                        (Step::Conflict(conflict), Conflicts::Replace) => {
                            report.replaced += 1;
                            report.erased += u64::from(!conflict.recyclable);
                        }
                        (Step::Conflict(_), Conflicts::KeepBoth) => report.kept_twice += 1,
                    }
                    report.restored_bytes += if writes { entry.size } else { 0 };
                }
            }
            if entry.step != Step::CreateFolder {
                report.remaining -= 1;
                let to_write = if writes { entry.size } else { 0 };
                reporter.advance(to_write.saturating_sub(reported.get()), 1, &entry.name);
            }
        }
        for (index, whole) in self.wholes.iter().enumerate() {
            if report.end != End::Completed {
                break;
            }
            let data = &self.review.applications[index];
            report.applications[index] = if data.is_written(index, choices) {
                let bin = data.recyclable.then_some(bin);
                let expected = data.state == Presence::Different;
                let tree = &mut self.trees[whole.tree];
                let pause = Pause { cancel, ask: &|| ask(index) };
                match whole.put(tree, &mut self.zip, expected, bin, &mut buffer, pause, &reporter) {
                    Ok(old) => {
                        report.problems.extend(whole.problems.iter().cloned());
                        report.restored += data.files;
                        report.restored_bytes += data.bytes;
                        match old {
                            Old::Nothing => Outcome::Restored,
                            Old::Recycled => Outcome::Replaced,
                            Old::Erased => Outcome::Erased,
                            Old::Aside(at) => {
                                let detail = paths::readable(&at);
                                let path = whole.name.clone();
                                report.problems.push(Problem {
                                    path,
                                    reason: Reason::OldAside,
                                    detail,
                                });
                                Outcome::SetAside
                            }
                        }
                    }
                    Err((_, Failure::Stop(end))) => {
                        report.end = end;
                        break;
                    }
                    Err((path, Failure::Problem(reason, detail))) => {
                        report.problems.push(Problem { path, reason, detail });
                        Outcome::Failed
                    }
                }
            } else if data.state == Presence::Identical {
                reporter.advance(0, data.files, &whole.name);
                match whole.unchanged(&mut self.trees[whole.tree]) {
                    Ok(()) => {
                        report.identical += data.files;
                        Outcome::Identical
                    }
                    Err(failure) => {
                        report.problems.push(failure.about(whole.name.clone()));
                        Outcome::Failed
                    }
                }
            } else if data.state == Presence::Absent && data.damaged > 0 {
                report.problems.extend(whole.problems.iter().cloned());
                Outcome::Failed
            } else {
                Outcome::Kept
            };
            if !matches!(report.applications[index], Outcome::Kept) {
                report.remaining -= data.files;
            }
        }
        report.seconds = started.elapsed().as_secs_f64();
        report
    }
}

impl Entry {
    /// Gives the content of this file in the archive.
    fn read(
        &self,
        zip: &mut Zip,
        buffer: &mut Vec<u8>,
        cancel: &AtomicBool,
        advance: &dyn Fn(u64),
        then: &mut dyn FnMut(Incoming) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let mut content = zip.by_index(self.index).map_err(|e| extract::unreadable(e.into()))?;
        then(Incoming { content: &mut content, modified: self.modified, buffer, cancel, advance })
    }
}

/// Waits for an application to be closed.
struct Pause<'a> {
    cancel: &'a AtomicBool,
    ask: &'a dyn Fn() -> Answer,
}

impl Pause<'_> {
    /// Tries until the application is closed, or until the person gives up.
    fn until_closed<T>(
        &self,
        mut attempt: impl FnMut() -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        loop {
            let refusal = match attempt() {
                Err(refusal @ Failure::Problem(Reason::Open, _)) => refusal,
                done => return done,
            };
            let answer = (self.ask)();
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Stop(End::Cancelled));
            }
            if answer == Answer::Skip {
                return Err(refusal);
            }
        }
    }
}

impl Whole {
    /// Fails when a file that was the same as in the archive is not any more.
    fn unchanged(&self, tree: &mut Tree) -> Result<(), Failure> {
        self.entries.iter().try_for_each(|entry| match &entry.step {
            Step::Keep { was } => tree.unchanged(&entry.path, was).map(|_| ()),
            _ => Ok(()),
        })
    }

    /// Writes the data next to its place, then puts it there. On error, says
    /// what it is about: one of the files, or the data itself.
    #[expect(clippy::too_many_arguments)]
    fn put(
        &self,
        tree: &mut Tree,
        zip: &mut Zip,
        expected: bool,
        bin: Option<&dyn RecycleBin>,
        buffer: &mut Vec<u8>,
        pause: Pause,
        reporter: &Reporter,
    ) -> Result<Old, (String, Failure)> {
        let cancel = pause.cancel;
        let about = |failure| (self.name.clone(), failure);
        // Checks again that the way there is allowed.
        tree.create_folder(&[]).map_err(about)?;
        let place = tree.root().join(&self.folder);
        let mut staging =
            pause.until_closed(|| Staging::create(&place, expected, cancel)).map_err(about)?;
        for entry in &self.entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(about(Failure::Stop(End::Cancelled)));
            }
            let advance = |bytes| reporter.advance(bytes, 0, &entry.name);
            let done = if entry.step == Step::CreateFolder {
                staging.create_folder(&entry.path)
            } else {
                entry
                    .read(zip, buffer, cancel, &advance, &mut |file| {
                        staging.write(&entry.path, file)
                    })
                    .inspect(|()| reporter.advance(0, 1, &entry.name))
            };
            done.map_err(|failure| (entry.name.clone(), failure))?;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(about(Failure::Stop(End::Cancelled)));
        }
        // The application may have been opened meanwhile. What was written stays.
        pause.until_closed(|| staging.exchange(expected, bin)).map_err(about)
    }
}

/// ZIP dates are local times. The default one stands for "unknown".
fn modification_time(date: zip::DateTime) -> Option<SystemTime> {
    let local = chrono::NaiveDateTime::try_from(date).ok()?;
    (date != zip::DateTime::default())
        .then(|| local.and_local_timezone(chrono::Local).earliest())
        .flatten()
        .map(SystemTime::from)
}
