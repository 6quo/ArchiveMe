//! Replaces application data as a whole. Whatever happens, what is in place is
//! entirely the old data or entirely the new: both only ever move complete.

use crate::{
    extract::{Failure, Incoming, TEMPORARY, Tree, check_unused, clear},
    paths::{move_new, readable},
    recycle::RecycleBin,
    restore::{End, Reason},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use walkdir::WalkDir;

/// The data an application has now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub files: u64,
    pub bytes: u64,
    /// The longest path in it, from its root.
    pub longest: PathBuf,
}

impl Current {
    /// Looks through no link. `None` when there is nothing, or only folders.
    pub fn measure(place: &Path, cancel: &AtomicBool) -> Option<Self> {
        let mut found = Self { files: 0, bytes: 0, longest: PathBuf::new() };
        let mut unknown = false;
        for entry in WalkDir::new(place).follow_links(false) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(entry) = entry else {
                // Not to be taken for nothing, unless it is just not there.
                unknown |= fs::symlink_metadata(place).is_ok();
                continue;
            };
            let relative = entry.path().strip_prefix(place).unwrap_or(entry.path());
            if relative.as_os_str().len() > found.longest.as_os_str().len() {
                found.longest = relative.to_path_buf();
            }
            if !entry.file_type().is_dir() {
                found.files += 1;
                found.bytes += entry.metadata().map_or(0, |m| m.len());
            }
        }
        (found.files > 0 || unknown).then_some(found)
    }
}

/// Fails when a program has a file of the data open.
fn check_closed(place: &Path, cancel: &AtomicBool) -> Result<(), Failure> {
    for entry in WalkDir::new(place).follow_links(false).into_iter().flatten() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Stop(End::Cancelled));
        }
        if entry.file_type().is_file() {
            check_unused(entry.path()).map_err(in_use)?;
        }
    }
    Ok(())
}

/// What an error means when it comes from the data an application has now.
fn in_use(error: io::Error) -> Failure {
    match error.raw_os_error() {
        // Windows denies moving a folder in which something is open.
        Some(5 | 32 | 33) => Failure::Problem(Reason::Open, error.to_string()),
        _ => error.into(),
    }
}

/// Where the current data waits while the new data takes its place. The name is
/// what the person will read in the Recycle Bin.
pub fn aside(place: &Path) -> PathBuf {
    let name = place.file_name().unwrap_or_default().to_string_lossy();
    let named = |suffix: &str| place.with_file_name(format!("{name} (avant restauration{suffix})"));
    let is_free = |path: &PathBuf| fs::symlink_metadata(path).is_err();
    std::iter::once(named(""))
        .chain((2..).map(|number| named(&format!(" {number}"))))
        .find(is_free)
        .expect("one of them is free")
}

/// Whether this is old data that [`aside`] named, and whose replacement is there.
/// Without one, it is all that the application has.
pub fn was_replaced(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some((original, number)) = name.rsplit_once(" (avant restauration") else { return false };
    let number = number.strip_suffix(')').map(|n| n.strip_prefix(' ').unwrap_or(n));
    number.is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        && path.with_file_name(original).exists()
}

/// Where the data that was there is now.
pub enum Old {
    /// There was none.
    Nothing,
    Recycled,
    Erased,
    /// Next to the new data, because it could not go further.
    Aside(PathBuf),
}

/// New data written next to its place, and removed unless it gets there.
pub struct Staging {
    folder: PathBuf,
    tree: Tree,
    place: PathBuf,
}

impl Staging {
    /// Fails without writing when the data cannot be replaced, or when some
    /// appeared although none was `expected`.
    pub fn create(place: &Path, expected: bool, cancel: &AtomicBool) -> Result<Self, Failure> {
        if expected {
            check_closed(place, cancel)?;
        } else if Current::measure(place, cancel).is_some() {
            return Err(Failure::Problem(Reason::Changed, String::new()));
        }
        let folder = place.with_file_name(TEMPORARY);
        // Left by a restore that was killed.
        clear(&folder)?;
        fs::create_dir(&folder)?;
        let tree = Tree::new(&folder, Arc::from([]));
        let staging = |tree| Self { folder: folder.clone(), tree, place: place.to_path_buf() };
        tree.map(staging).map_err(|error| {
            let _ = fs::remove_dir(&folder);
            error.into()
        })
    }

    /// `names` start with that of the data itself.
    pub fn create_folder(&mut self, names: &[String]) -> Result<(), Failure> {
        self.tree.create_folder(names)
    }

    pub fn write(&mut self, names: &[String], file: Incoming) -> Result<(), Failure> {
        self.tree.write(names, file)
    }

    /// Puts the new data in place. Without a bin, the current data is deleted.
    /// On error, the current data is in place, and it can be tried again.
    pub fn exchange(&self, expected: bool, bin: Option<&dyn RecycleBin>) -> Result<Old, Failure> {
        let place = &self.place;
        let staged = self.folder.join(place.file_name().unwrap_or_default());
        if !expected || fs::symlink_metadata(place).is_err() {
            // Folders without any file may be there.
            if Current::measure(place, &AtomicBool::new(false)).is_none() {
                remove_empty_folders(place);
            }
            relocate(&staged, place).map_err(|error| match error.kind() {
                _ if fs::symlink_metadata(place).is_ok() => {
                    Failure::Problem(Reason::Changed, error.to_string())
                }
                _ => error.into(),
            })?;
            return Ok(Old::Nothing);
        }
        let aside = aside(place);
        relocate(place, &aside).map_err(in_use)?;
        if let Err(error) = relocate(&staged, place) {
            return Err(match relocate(&aside, place) {
                Ok(()) => error.into(),
                Err(_) => stranded(&aside),
            });
        }
        let Some(bin) = bin else {
            return Ok(match clear(&aside) {
                Ok(()) => Old::Erased,
                Err(_) => Old::Aside(aside),
            });
        };
        let measure = || Current::measure(&aside, &AtomicBool::new(false));
        let before = measure();
        let refusal = bin.recycle(&aside).err();
        if fs::symlink_metadata(&aside).is_err() {
            return Ok(Old::Recycled);
        }
        let error = refusal.unwrap_or_else(|| io::Error::other("it did not leave"));
        // The person was not told that the old data would be lost, so it comes
        // back, unless that would no longer be all of it.
        if measure() != before || relocate(place, &staged).is_err() {
            return Ok(Old::Aside(aside));
        }
        Err(match relocate(&aside, place) {
            Ok(()) => Failure::Problem(Reason::NotRecycled, error.to_string()),
            Err(_) => match relocate(&staged, place) {
                Ok(()) => return Ok(Old::Aside(aside)),
                Err(_) => stranded(&aside),
            },
        })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn stranded(aside: &Path) -> Failure {
    Failure::Problem(Reason::Aside, readable(aside))
}

/// Removes folders that hold no file at any depth, and nothing else.
fn remove_empty_folders(root: &Path) {
    for entry in WalkDir::new(root).follow_links(false).contents_first(true).into_iter().flatten() {
        if entry.file_type().is_dir() {
            // Refused by Windows when something is inside.
            let _ = fs::remove_dir(entry.path());
        }
    }
}

/// Moves a whole folder at once. Antivirus programs briefly open what was just
/// written, which stops it from moving.
fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..10 {
        match move_new(from, to) {
            Err(error) if matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {
                thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
    move_new(from, to)
}
