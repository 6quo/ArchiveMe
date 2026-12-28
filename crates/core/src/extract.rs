//! Puts files on disk under names an archive chose, without ever leaving the
//! chosen folder, writing to a protected one, replacing a file unless asked to,
//! or showing an unfinished one.

use crate::{
    archive::{CHUNK, is_device_lost},
    paths::{self, is_plain_name, is_within},
    recycle::RecycleBin,
    restore::{End, Reason},
};
use std::{
    collections::HashMap,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

/// Files are written under this name next to their place, then renamed.
pub const TEMPORARY: &str = "~archiveme.partial";

/// Splits an archive path into plain names, or refuses it.
pub fn safe_path(archive_path: &str) -> Option<Vec<String>> {
    let safe = |name: &str| is_plain_name(name) && !name.eq_ignore_ascii_case(TEMPORARY);
    archive_path.split('/').map(|name| safe(name).then(|| name.to_owned())).collect()
}

pub enum Failure {
    /// This file cannot be restored; others can.
    Problem(Reason, String),
    /// Nothing more can be restored. This file is left out entirely.
    Stop(End),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        let reason = match (error.raw_os_error(), error.kind()) {
            (_, io::ErrorKind::StorageFull) => return Self::Stop(End::DiskFull),
            (Some(32 | 33), _) => Reason::Locked,
            (_, io::ErrorKind::PermissionDenied) => Reason::AccessDenied,
            _ => Reason::Write,
        };
        Self::Problem(reason, error.to_string())
    }
}

impl Failure {
    /// For when nothing is being written: every failure is about one file.
    pub fn into_problem(self) -> (Reason, String) {
        match self {
            Self::Problem(reason, detail) => (reason, detail),
            Self::Stop(_) => (Reason::Write, String::new()),
        }
    }
}

fn problem<T>(reason: Reason) -> Result<T, Failure> {
    Err(Failure::Problem(reason, String::new()))
}

/// What an error means when it comes from the archive, not from the target.
pub fn unreadable(error: io::Error) -> Failure {
    if is_device_lost(&error) {
        Failure::Stop(End::ArchiveLost)
    } else {
        Failure::Problem(Reason::Damaged, error.to_string())
    }
}

/// A file as it was found, to notice later that it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
}

impl From<Metadata> for Stamp {
    fn from(found: Metadata) -> Self {
        Self { size: found.len(), created: found.created().ok(), modified: found.modified().ok() }
    }
}

/// A folder to restore into. It may not exist yet, and looking never creates it.
pub struct Tree {
    /// Free of links, so that everything below it is really below it.
    root: PathBuf,
    /// Free of links too.
    protected: Arc<[PathBuf]>,
    /// Folders known to exist and to be allowed, by path below the root.
    folders: HashMap<String, PathBuf>,
}

impl Tree {
    pub fn new(root: &Path, protected: Arc<[PathBuf]>) -> io::Result<Self> {
        Ok(Self { root: paths::real(root)?, protected, folders: HashMap::new() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Checks every folder again from now on.
    pub fn forget(&mut self) {
        self.folders.clear();
    }

    /// Whether a folder exists.
    pub fn has_folder(&mut self, names: &[String]) -> Result<bool, Failure> {
        Ok(self.folder(names, false)?.is_some())
    }

    pub fn create_folder(&mut self, names: &[String]) -> Result<(), Failure> {
        self.folder(names, true).map(|_| ())
    }

    /// Goes down to a folder, through no link. `None` when it does not exist and
    /// should not be created.
    fn folder(&mut self, names: &[String], create: bool) -> Result<Option<PathBuf>, Failure> {
        if let Some(known) = self.folders.get(&names.join("/")) {
            return Ok(Some(known.clone()));
        }
        let mut path = self.root.clone();
        for depth in 0..=names.len() {
            if depth > 0 {
                path.push(&names[depth - 1]);
            }
            let key = names[..depth].join("/");
            if let Some(known) = self.folders.get(&key) {
                path.clone_from(known);
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(found) if found.is_symlink() => return problem(Reason::Link),
                // Under a short name, it could be another folder than it seems.
                Ok(found) if found.is_dir() => path = path.canonicalize()?,
                Ok(_) => return problem(Reason::Taken),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    self.allow(&names[depth..].iter().fold(path.clone(), |p, n| p.join(n)))?;
                    match (create, depth) {
                        (false, _) => return Ok(None),
                        (true, 0) => fs::create_dir_all(&path)?,
                        (true, _) => fs::create_dir(&path)?,
                    }
                }
                Err(error) => return Err(error.into()),
            }
            self.allow(&path)?;
            self.folders.insert(key, path.clone());
        }
        Ok(Some(path))
    }

    fn allow(&self, path: &Path) -> Result<(), Failure> {
        let protected = self.protected.iter().any(|p| is_within(path, p));
        if protected { problem(Reason::Protected) } else { Ok(()) }
    }

    /// The file that already has this place, if any.
    pub fn look(&mut self, names: &[String]) -> Result<Option<(PathBuf, Stamp)>, Failure> {
        let (name, parents) = names.split_last().expect("a file has a name");
        let Some(folder) = self.folder(parents, false)? else { return Ok(None) };
        let place = folder.join(name);
        match fs::symlink_metadata(&place) {
            Ok(found) if found.is_symlink() => problem(Reason::Link),
            Ok(found) if found.is_file() => Ok(Some((place, found.into()))),
            Ok(_) => problem(Reason::Taken),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Fails when what was seen at a place is not there any more.
    pub fn unchanged(&mut self, names: &[String], was: &Stamp) -> Result<PathBuf, Failure> {
        match self.look(names)? {
            Some((place, is)) if is == *was => Ok(place),
            _ => problem(Reason::Changed),
        }
    }

    /// Writes a file whose place was free, and still has to be.
    pub fn write(&mut self, names: &[String], file: Incoming) -> Result<(), Failure> {
        if self.look(names)?.is_some() {
            return problem(Reason::Changed);
        }
        let (name, parents) = names.split_last().expect("a file has a name");
        let folder = self.folder(parents, true)?.expect("it was just created");
        let place = folder.join(name);
        let temporary = Temporary::write(&folder, file)?;
        paths::move_new(&temporary.path, &place).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => Failure::Problem(Reason::Changed, String::new()),
            _ => error.into(),
        })
    }

    /// Puts a file in the place of the one seen as `was`, which goes to the bin,
    /// or is lost without one. The new file is complete before the other moves.
    pub fn replace(
        &mut self,
        names: &[String],
        was: &Stamp,
        bin: Option<&dyn RecycleBin>,
        file: Incoming,
    ) -> Result<(), Failure> {
        let place = self.unchanged(names, was)?;
        check_unused(&place)?;
        let temporary = Temporary::write(place.parent().expect("it is a file"), file)?;
        // Writing may have taken a while.
        self.unchanged(names, was)?;
        check_unused(&place)?;
        let Some(bin) = bin else {
            return Ok(paths::move_over(&temporary.path, &place)?);
        };
        let recycled = bin.recycle(&place).map_err(|error| match error.into() {
            Failure::Problem(reason @ (Reason::Locked | Reason::AccessDenied), detail) => {
                Failure::Problem(reason, detail)
            }
            // It left without the bin saying where it went.
            Failure::Problem(_, detail) if !place.exists() => {
                Failure::Problem(Reason::InBin, detail)
            }
            Failure::Problem(_, detail) => Failure::Problem(Reason::NotRecycled, detail),
            stop => stop,
        })?;
        let Err(error) = paths::move_new(&temporary.path, &place) else { return Ok(()) };
        match bin.put_back(&recycled, &place) {
            Ok(()) => Err(error.into()),
            Err(_) => Err(Failure::Problem(Reason::InBin, error.to_string())),
        }
    }
}

/// Fails when a program has the file open, unless it only reads it and lets
/// others move it.
pub fn check_unused(place: &Path) -> io::Result<()> {
    let sharing = FILE_SHARE_READ | FILE_SHARE_DELETE;
    File::options().access_mode(DELETE).share_mode(sharing).open(place).map(|_| ())
}

/// Deletes whatever has this name, a link rather than what it leads to.
pub fn clear(path: &Path) -> io::Result<()> {
    let found = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        found => found?,
    };
    match (found.is_dir(), found.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0) {
        (true, _) => fs::remove_dir_all(path),
        // A link to a folder.
        (false, true) => fs::remove_dir(path),
        (false, false) => fs::remove_file(path),
    }
}

/// A file on its way out of an archive.
pub struct Incoming<'a> {
    pub content: &'a mut dyn Read,
    pub modified: Option<SystemTime>,
    pub buffer: &'a mut Vec<u8>,
    pub cancel: &'a AtomicBool,
    pub advance: &'a dyn Fn(u64),
}

/// An unfinished file, deleted unless it gets its name.
struct Temporary {
    path: PathBuf,
    file: File,
}

impl Temporary {
    fn create(path: PathBuf) -> io::Result<Self> {
        // Left by a restore that was killed. Removing it rather than writing
        // over it also gets rid of a link someone would have planted there.
        clear(&path)?;
        let file = File::create_new(&path)?;
        Ok(Self { path, file })
    }

    fn write(folder: &Path, incoming: Incoming) -> Result<Self, Failure> {
        let Incoming { content, modified, buffer, cancel, advance } = incoming;
        let temporary = Self::create(folder.join(TEMPORARY))?;
        let mut file = &temporary.file;
        buffer.resize(CHUNK, 0);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Failure::Stop(End::Cancelled));
            }
            let n = content.read(buffer).map_err(unreadable)?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n])?;
            advance(n as u64);
        }
        if let Some(modified) = modified {
            file.set_modified(modified)?;
        }
        Ok(temporary)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // Already gone when it was renamed.
        let _ = fs::remove_file(&self.path);
    }
}
