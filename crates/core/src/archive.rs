//! Writes, verifies and recognises ArchiveMe archives.

use crate::{
    issue::Issue,
    paths::wildcard_match,
    plan::{Item, Plan, PlannedFile},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use zip::{
    CompressionMethod, ZipArchive, ZipWriter,
    result::ZipError,
    write::{PreparedZipFile, SimpleFileOptions},
};

/// Describes the backup from inside the archive, so it can be restored by hand.
pub const MANIFEST: &str = "archiveme.json";
/// Raised only when an older ArchiveMe could misread the manifest.
pub(crate) const MANIFEST_FORMAT: u64 = 1;
/// ZIP comment. Being the last bytes of the file, it is cheap to look for.
pub(crate) const SIGNATURE: &str = "Created by ArchiveMe";
/// Files up to this size are compressed in parallel, in memory.
const IN_MEMORY_LIMIT: u64 = 4 * 1024 * 1024;
pub(crate) const CHUNK: usize = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Store,
    Fast,
    #[default]
    Normal,
    Max,
}

impl Level {
    pub(crate) fn deflate(self) -> Option<i64> {
        match self {
            Level::Store => None,
            Level::Fast => Some(1),
            Level::Normal => Some(6),
            Level::Max => Some(9),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Compressing,
    Verifying,
    Restoring,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    pub current: String,
}

/// The outcome of a backup whose archive exists and passed verification.
/// It is complete only when `issues` is empty.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub path: PathBuf,
    pub files: u64,
    pub source_bytes: u64,
    pub archive_bytes: u64,
    pub seconds: f64,
    pub issues: Vec<Issue>,
    pub excluded: u64,
    pub previous_backups: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("cancelled")]
    Cancelled,
    #[error("nothing to back up")]
    Empty,
    #[error("{0} already exists")]
    AlreadyExists(PathBuf),
    #[error("the destination disk is full")]
    DiskFull,
    #[error("cannot write the archive: {0}")]
    Write(String),
    #[error("the archive failed verification: {0}")]
    Corrupt(String),
}

impl From<io::Error> for BackupError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull => Self::DiskFull,
            _ => Self::Write(error.to_string()),
        }
    }
}

impl From<ZipError> for BackupError {
    fn from(error: ZipError) -> Self {
        match error {
            ZipError::Io(io) => io.into(),
            other => Self::Write(other.to_string()),
        }
    }
}

/// Formats that are already compressed: deflating them only wastes time.
pub(crate) fn compresses_well(path: &Path) -> bool {
    const PACKED: &[&str] = &[
        "7z", "aac", "apk", "avi", "avif", "br", "bz2", "cab", "docx", "epub", "flac", "gif", "gz",
        "heic", "jar", "jpeg", "jpg", "kdbx", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "mpg",
        "odt", "ogg", "opus", "png", "pptx", "rar", "vsix", "webm", "webp", "whl", "wma", "wmv",
        "woff", "woff2", "xlsx", "xz", "zip", "zst",
    ];
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    !extension.is_some_and(|e| PACKED.binary_search(&e.as_str()).is_ok())
}

pub(crate) fn worker_count() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8)
}

/// Version 1 left nothing in its archives to know them by, except this name.
/// Later versions use it too.
pub(crate) fn has_default_name(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    wildcard_match("backup_????????_??????.zip", &name)
        && name[7..name.len() - 4].bytes().all(|b| b.is_ascii_digit() || b == b'_')
}

/// True for archives written by this application, and for those named by v1.
pub fn is_archiveme_archive(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if !wildcard_match("*.zip", &name) {
        return false;
    }
    if has_default_name(path) {
        return true;
    }
    let tail = || -> io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::End(-(SIGNATURE.len() as i64)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    tail().is_ok_and(|bytes| bytes == SIGNATURE.as_bytes())
}

pub(crate) struct Reporter<'a> {
    notify: &'a (dyn Fn(Progress) + Sync),
    last: Mutex<Option<Instant>>,
    phase: Phase,
    total_bytes: u64,
    total_files: u64,
    bytes: AtomicU64,
    files: AtomicU64,
}

impl<'a> Reporter<'a> {
    pub(crate) fn new(
        notify: &'a (dyn Fn(Progress) + Sync),
        phase: Phase,
        bytes: u64,
        files: u64,
    ) -> Self {
        Self {
            notify,
            last: Mutex::new(None),
            phase,
            total_bytes: bytes,
            total_files: files,
            bytes: AtomicU64::new(0),
            files: AtomicU64::new(0),
        }
    }

    pub(crate) fn advance(&self, bytes: u64, files: u64, current: &str) {
        let done_bytes = self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let done_files = self.files.fetch_add(files, Ordering::Relaxed) + files;
        let Ok(mut last) = self.last.try_lock() else { return };
        if last.is_some_and(|t| t.elapsed() < PROGRESS_INTERVAL) && done_files < self.total_files {
            return;
        }
        *last = Some(Instant::now());
        (self.notify)(Progress {
            phase: self.phase,
            done_bytes: done_bytes.min(self.total_bytes),
            total_bytes: self.total_bytes,
            done_files,
            total_files: self.total_files,
            current: current.to_owned(),
        });
    }
}

/// Removes the unfinished archive unless the backup reached its end.
struct PartialFile {
    path: PathBuf,
    keep: bool,
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Creates `destination\name.zip`. The archive only appears under its final
/// name once it is fully written and every entry has been read back.
pub fn create(
    plan: Plan,
    destination: &Path,
    name: &str,
    level: Level,
    cancel: &AtomicBool,
    notify: &(dyn Fn(Progress) + Sync),
) -> Result<Report, BackupError> {
    let started = Instant::now();
    if plan.files.is_empty() && plan.empty_dirs.is_empty() {
        return Err(BackupError::Empty);
    }
    let target = destination.join(format!("{name}.zip"));
    if target.exists() {
        return Err(BackupError::AlreadyExists(target));
    }
    let partial_path = destination.join(format!("{name}.zip.partial"));
    let file = File::create(&partial_path)?;
    // `write` takes the handle and closes it, so the guard can always delete.
    let mut partial = PartialFile { path: partial_path, keep: false };

    let written = write(&plan, file, level, cancel, notify)?;
    verify(&partial.path, cancel, notify)?;

    // `rename` would silently replace a file created in the meantime.
    if target.exists() {
        return Err(BackupError::AlreadyExists(target));
    }
    fs::rename(&partial.path, &target)?;
    partial.keep = true;

    Ok(Report {
        archive_bytes: fs::metadata(&target)?.len(),
        path: target,
        files: written.files,
        source_bytes: written.bytes,
        seconds: started.elapsed().as_secs_f64(),
        issues: written.issues,
        excluded: plan.excluded.iter().sum(),
        previous_backups: plan.previous_backups,
    })
}

struct Written {
    files: u64,
    bytes: u64,
    /// Files and bytes of each item, in the order of the plan's items.
    items: Vec<(u64, u64)>,
    issues: Vec<Issue>,
}

impl Written {
    fn add(&mut self, file: &PlannedFile, bytes: u64) {
        self.files += 1;
        self.bytes += bytes;
        let (files, total) = &mut self.items[file.item];
        *files += 1;
        *total += bytes;
    }
}

enum Packed {
    Ready(PreparedZipFile),
    Unreadable(Issue),
}

fn write(
    plan: &Plan,
    file: File,
    level: Level,
    cancel: &AtomicBool,
    notify: &(dyn Fn(Progress) + Sync),
) -> Result<Written, BackupError> {
    let reporter = Reporter::new(notify, Phase::Compressing, plan.bytes, plan.files.len() as u64);
    let mut zip = ZipWriter::new(BufWriter::with_capacity(CHUNK, file));
    zip.set_comment(SIGNATURE)?;
    let mut written = Written {
        files: 0,
        bytes: 0,
        items: vec![(0, 0); plan.items.len()],
        issues: plan.issues.clone(),
    };

    for dir in &plan.empty_dirs {
        zip.add_directory(dir.as_str(), SimpleFileOptions::default())?;
    }

    let (small, large): (Vec<_>, Vec<_>) =
        plan.files.iter().partition(|f| f.size <= IN_MEMORY_LIMIT);

    // Small files: compressed by a pool, written here. The bounded channel caps
    // memory when the disk is slower than the processors.
    let workers = worker_count();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (sender, receiver) =
        mpsc::sync_channel::<(&PlannedFile, Result<Packed, ZipError>)>(workers);
    thread::scope(|scope| {
        for _ in 0..workers.min(small.len()) {
            let sender = sender.clone();
            let (small, next, stop) = (&small, &next, &stop);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                    let Some(file) = small.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                    if sender.send((file, pack(file, level))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        let mut consume = || -> Result<(), BackupError> {
            for (file, packed) in &receiver {
                match packed? {
                    Packed::Ready(prepared) => {
                        let bytes = prepared.uncompressed_size();
                        zip.add_prepared_file(prepared)?;
                        written.add(file, bytes);
                    }
                    Packed::Unreadable(issue) => written.issues.push(issue),
                }
                reporter.advance(file.size, 1, &file.archive_path);
            }
            Ok(())
        };
        let result = consume();
        if result.is_err() {
            // Unblock workers waiting on a full channel so the scope can end.
            stop.store(true, Ordering::Relaxed);
            while receiver.recv().is_ok() {}
        }
        result
    })?;

    for file in large {
        stream(&mut zip, file, level, cancel, &reporter, &mut written)?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(BackupError::Cancelled);
    }

    zip.start_file(MANIFEST, options(None, Path::new(MANIFEST), Level::Normal))?;
    zip.write_all(&manifest(plan, &written)?)?;
    let file = zip.finish()?.into_inner().map_err(io::IntoInnerError::into_error)?;
    file.sync_all()?;
    Ok(written)
}

fn options(modified: Option<SystemTime>, path: &Path, level: Level) -> SimpleFileOptions {
    let options = SimpleFileOptions::default();
    let options = match level.deflate() {
        Some(deflate) if compresses_well(path) => {
            options.compression_method(CompressionMethod::Deflated).compression_level(Some(deflate))
        }
        _ => options.compression_method(CompressionMethod::Stored),
    };
    // ZIP dates start in 1980; anything older keeps the format's default.
    modified
        .map(|t| chrono::DateTime::<chrono::Local>::from(t).naive_local())
        .and_then(|t| zip::DateTime::try_from(t).ok())
        .map_or(options, |t| options.last_modified_time(t))
}

fn pack(file: &PlannedFile, level: Level) -> Result<Packed, ZipError> {
    match fs::read(&file.path) {
        Ok(data) => PreparedZipFile::from_data(
            file.archive_path.as_str(),
            options(file.modified, &file.path, level),
            &data,
        )
        .map(Packed::Ready),
        Err(error) => Ok(Packed::Unreadable(Issue::from_io(file.item, &file.path, &error))),
    }
}

fn stream<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    file: &PlannedFile,
    level: Level,
    cancel: &AtomicBool,
    reporter: &Reporter,
    written: &mut Written,
) -> Result<(), BackupError> {
    let mut reported = 0;
    let mut input = match File::open(&file.path) {
        Ok(input) => input,
        Err(error) => {
            written.issues.push(Issue::from_io(file.item, &file.path, &error));
            reporter.advance(file.size, 1, &file.archive_path);
            return Ok(());
        }
    };
    // ZIP64 well before the 4 GiB limit: the file may grow while it is read.
    let options = options(file.modified, &file.path, level).large_file(file.size >= 1 << 30);
    zip.start_file(file.archive_path.as_str(), options)?;
    let mut buffer = vec![0; CHUNK];
    let mut copied = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(BackupError::Cancelled);
        }
        match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                zip.write_all(&buffer[..n])?;
                copied += n as u64;
                let step = (n as u64).min(file.size - reported);
                reported += step;
                reporter.advance(step, 0, &file.archive_path);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                // A truncated copy would look like a good one: drop the entry.
                zip.abort_file()?;
                written.issues.push(Issue::from_io(file.item, &file.path, &error));
                reporter.advance(file.size - reported, 1, &file.archive_path);
                return Ok(());
            }
        }
    }
    written.add(file, copied);
    reporter.advance(file.size - reported, 1, &file.archive_path);
    Ok(())
}

#[derive(Serialize)]
struct ItemRecord<'a> {
    #[serde(flatten)]
    item: &'a Item,
    files: u64,
    bytes: u64,
    unsaved: usize,
    excluded: u64,
}

fn manifest(plan: &Plan, written: &Written) -> Result<Vec<u8>, BackupError> {
    let items: Vec<_> = plan
        .items
        .iter()
        .zip(&written.items)
        .enumerate()
        .map(|(index, (item, &(files, bytes)))| ItemRecord {
            item,
            files,
            bytes,
            unsaved: written.issues.iter().filter(|issue| issue.item == index).count(),
            excluded: plan.excluded[index],
        })
        .collect();
    serde_json::to_vec_pretty(&serde_json::json!({
        "application": "ArchiveMe",
        "format": MANIFEST_FORMAT,
        "version": env!("CARGO_PKG_VERSION"),
        "createdAt": chrono::Local::now().to_rfc3339(),
        "origin": plan.origin,
        "files": written.files,
        "bytes": written.bytes,
        "items": items,
        "sources": plan.sources,
        "notSaved": written.issues,
    }))
    .map_err(|e| BackupError::Write(e.to_string()))
}

/// Reads the whole archive back before it is given its name.
fn verify(
    path: &Path,
    cancel: &AtomicBool,
    notify: &(dyn Fn(Progress) + Sync),
) -> Result<(), BackupError> {
    let corrupt = |e: ZipError| BackupError::Corrupt(e.to_string());
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?)).map_err(corrupt)?;
    let entries: Vec<usize> = (0..zip.len()).collect();
    let mut total = 0;
    for &index in &entries {
        total += zip.by_index_raw(index).map_err(corrupt)?.size();
    }
    let reporter = Reporter::new(notify, Phase::Verifying, total, entries.len() as u64);
    let damage = Mutex::new(None);
    let stop_at_first = |_, found| match found {
        Found::Damaged(detail) => {
            *damage.lock().unwrap() = Some(detail);
            ControlFlow::Break(())
        }
        _ => ControlFlow::Continue(()),
    };
    read_back(path, &entries, &reporter, cancel, &|_| None, &stop_at_first).map_err(corrupt)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(BackupError::Cancelled);
    }
    damage.into_inner().unwrap().map_or(Ok(()), |detail| Err(BackupError::Corrupt(detail)))
}

/// What reading an entry in full showed.
pub(crate) enum Found {
    Damaged(String),
    Intact,
    /// Intact, and identical or not to the file it was compared with, unless
    /// that file could not be read.
    Compared(io::Result<bool>),
}

/// Reads entries in full, in parallel; the ZIP reader checks each CRC-32. Each
/// is compared with the file `other` gives for it, if any. `found` is told the
/// result and decides whether to go on. An error means that the archive itself
/// can no longer be read. Returns early when cancelled.
pub(crate) fn read_back(
    path: &Path,
    entries: &[usize],
    reporter: &Reporter,
    cancel: &AtomicBool,
    other: &(dyn Fn(usize) -> Option<PathBuf> + Sync),
    found: &(dyn Fn(usize, Found) -> ControlFlow<()> + Sync),
) -> Result<(), ZipError> {
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let check = || -> Result<(), ZipError> {
        let file = BufReader::with_capacity(CHUNK, File::open(path)?);
        let mut archive = ZipArchive::new(file)?;
        let mut buffers = [vec![0; CHUNK], vec![0; CHUNK]];
        while !stop.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
            let Some(&index) = entries.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
            let mut comparison = other(index).map(|path| Comparison::with(&path));
            let read = read_entry(
                &mut archive,
                index,
                &mut buffers,
                comparison.as_mut(),
                reporter,
                cancel,
            );
            // Half read, it proves nothing.
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let result = match read {
                Ok(()) => comparison.map_or(Found::Intact, |c| Found::Compared(c.finish())),
                Err(ZipError::Io(error)) if is_device_lost(&error) => {
                    return Err(ZipError::Io(error));
                }
                Err(error) => Found::Damaged(error.to_string()),
            };
            if found(index, result).is_break() {
                stop.store(true, Ordering::Relaxed);
            }
        }
        Ok(())
    };
    thread::scope(|scope| {
        let threads: Vec<_> = (0..worker_count().min(4).min(entries.len()))
            .map(|_| {
                scope.spawn(|| {
                    let result = check();
                    if result.is_err() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    result
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| {
                t.join().unwrap_or_else(|_| Err(io::Error::other("the reader panicked").into()))
            })
            .collect()
    })
}

/// Compares a file with content that comes piece by piece.
struct Comparison {
    /// `None` once a difference was found.
    file: io::Result<Option<File>>,
}

impl Comparison {
    fn with(path: &Path) -> Self {
        Self { file: File::open(path).map(Some) }
    }

    fn next(&mut self, piece: &[u8], buffer: &mut [u8]) {
        let Ok(Some(file)) = &mut self.file else { return };
        let buffer = &mut buffer[..piece.len()];
        match file.read_exact(buffer) {
            Ok(()) if buffer == piece => {}
            Ok(()) => self.file = Ok(None),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => self.file = Ok(None),
            Err(error) => self.file = Err(error),
        }
    }

    fn finish(self) -> io::Result<bool> {
        let Some(mut file) = self.file? else { return Ok(false) };
        Ok(file.read(&mut [0])? == 0)
    }
}

fn read_entry(
    archive: &mut ZipArchive<BufReader<File>>,
    index: usize,
    [buffer, spare]: &mut [Vec<u8>; 2],
    mut comparison: Option<&mut Comparison>,
    reporter: &Reporter,
    cancel: &AtomicBool,
) -> Result<(), ZipError> {
    let mut entry = archive.by_index(index)?;
    let name = String::from_utf8_lossy(entry.name_raw()).into_owned();
    let (size, mut read) = (entry.size(), 0);
    while !cancel.load(Ordering::Relaxed) {
        let n = entry.read(buffer)?;
        read += n as u64;
        // The size it claims is what space is counted by: it must be true.
        if read > size || (n == 0 && read < size) {
            return Err(io::Error::other(format!("{name} is not {size} bytes long")).into());
        }
        if n == 0 {
            break;
        }
        if let Some(comparison) = &mut comparison {
            comparison.next(&buffer[..n], spare);
        }
        reporter.advance(n as u64, 0, &name);
    }
    reporter.advance(0, 1, &name);
    Ok(())
}

/// The disk went away, as opposed to a damaged part of it (23 and 1117).
pub(crate) fn is_device_lost(error: &io::Error) -> bool {
    error.raw_os_error().is_some_and(|code| !matches!(code, 23 | 1117))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_extensions() {
        assert!(!compresses_well(Path::new("a.JPG")));
        assert!(!compresses_well(Path::new("a.zst")));
        assert!(!compresses_well(Path::new("a.7z")));
        assert!(compresses_well(Path::new("a.txt")));
        assert!(compresses_well(Path::new("Makefile")));
    }

    #[test]
    fn damage_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("a", options(None, Path::new("a"), Level::Store)).unwrap();
        zip.write_all(&[7; 1000]).unwrap();
        zip.finish().unwrap();
        let ok = AtomicBool::new(false);
        verify(&path, &ok, &|_| {}).unwrap();

        let mut bytes = fs::read(&path).unwrap();
        bytes[500] ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(matches!(verify(&path, &ok, &|_| {}), Err(BackupError::Corrupt(_))));
    }
}
