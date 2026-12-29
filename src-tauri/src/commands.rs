//! The boundary with the UI: translates calls to `archiveme_core`, which does
//! all the work, and moves that work off the main thread.

use crate::App;
use archiveme_core::{
    archive::{self, BackupError, Level, Progress, Report},
    catalog::{Category, PRESETS},
    destination::{self, ArchiveFile, DestinationInfo},
    estimate::{self, Estimate},
    paths::{self, FolderRejection},
    plan::{self, Selection},
    restore::{
        self, Answer, Choices, Conflicts, Contents, OpenError, Request, RestoreError, Review,
    },
    settings::Settings,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tauri::{AppHandle, Manager, State, ipc::Channel};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// The UI words its own message from `kind`; `detail` is for diagnosis.
#[derive(Debug, Serialize)]
pub struct Error {
    kind: &'static str,
    detail: String,
    /// The items it is about, if any, by index in the archive.
    items: Vec<usize>,
}

impl Error {
    fn new(kind: &'static str, detail: impl ToString) -> Self {
        Self { kind, detail: detail.to_string(), items: Vec::new() }
    }

    fn about(self, items: &[usize]) -> Self {
        Self { items: items.to_vec(), ..self }
    }
}

impl From<BackupError> for Error {
    fn from(error: BackupError) -> Self {
        let kind = match error {
            BackupError::Cancelled => "cancelled",
            BackupError::Empty => "empty",
            BackupError::AlreadyExists(_) => "alreadyExists",
            BackupError::DiskFull => "diskFull",
            BackupError::Write(_) => "write",
            BackupError::Corrupt(_) => "corrupt",
        };
        Self::new(kind, error)
    }
}

impl From<FolderRejection> for Error {
    fn from(error: FolderRejection) -> Self {
        let kind = match error {
            FolderRejection::NotAFolder => "notAFolder",
            FolderRejection::SystemFolder => "systemFolder",
        };
        Self::new(kind, error)
    }
}

impl From<OpenError> for Error {
    fn from(error: OpenError) -> Self {
        let kind = match error {
            OpenError::Unreadable(_) => "unreadable",
            OpenError::Damaged(_) => "damaged",
            OpenError::Version1 => "version1",
            OpenError::Foreign => "foreign",
            OpenError::TooRecent => "tooRecent",
        };
        Self::new(kind, error)
    }
}

impl From<RestoreError> for Error {
    fn from(error: RestoreError) -> Self {
        let kind = match error {
            RestoreError::Archive(error) => return error.into(),
            RestoreError::Cancelled => "cancelled",
            RestoreError::Empty => "nothingToRestore",
            RestoreError::NoSpace { disk, .. } => {
                return Self::new("noSpace", disk.display());
            }
            RestoreError::Undecided { item } => {
                return Self::new("undecided", error).about(&[item]);
            }
            RestoreError::Folder(reason) => return refused_target(reason),
            RestoreError::Place { item, reason } => return refused_target(reason).about(&[item]),
            RestoreError::Overlap { items } => return Self::new("overlap", error).about(&items),
        };
        Self::new(kind, error)
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| Error::new("internal", e))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetView {
    id: &'static str,
    label: &'static str,
    category: Category,
    path: PathBuf,
    available: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Startup {
    presets: Vec<PresetView>,
    settings: Settings,
    destination: PathBuf,
    name: String,
}

/// Called once by each page. If one was reloaded, nobody follows its job any
/// more: it stops, rather than wait for answers that cannot come.
#[tauri::command]
pub async fn load(app: State<'_, App>) -> Result<Startup, Error> {
    app.cancel_job.store(true, Ordering::Relaxed);
    *app.analysis.lock().unwrap() = None;
    let (locations, file) = (app.locations.clone(), app.settings_file.clone());
    blocking(move || {
        let settings = Settings::load(&file);
        Ok(Startup {
            presets: PRESETS
                .iter()
                .map(|p| PresetView {
                    id: p.id,
                    label: p.label,
                    category: p.category,
                    path: p.location(&locations),
                    available: !p.resolve(&locations).is_empty(),
                })
                .collect(),
            destination: settings.destination.clone().unwrap_or(locations.desktop),
            settings,
            name: destination::default_name(),
        })
    })
    .await
}

#[tauri::command]
pub async fn save_settings(app: State<'_, App>, settings: Settings) -> Result<(), Error> {
    let file = app.settings_file.clone();
    blocking(move || settings.save(&file).map_err(|e| Error::new("settings", e))).await
}

/// Size on disk of a selection, exclusions applied.
#[tauri::command]
pub async fn measure(
    app: State<'_, App>,
    selection: Selection,
    destination: PathBuf,
) -> Result<u64, Error> {
    let locations = app.locations.clone();
    blocking(move || {
        plan::build(&selection, &locations, &destination, &AtomicBool::new(false))
            .map(|plan| plan.bytes)
            .map_err(|_| BackupError::Cancelled.into())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    files: usize,
    bytes: u64,
    estimate: Estimate,
    unreadable: usize,
    previous_backups: u64,
}

#[tauri::command]
pub async fn summarize(
    app: State<'_, App>,
    selection: Selection,
    destination: PathBuf,
    level: Level,
) -> Result<Summary, Error> {
    let cancel = Arc::new(AtomicBool::new(false));
    std::mem::replace(&mut *app.cancel_summary.lock().unwrap(), cancel.clone())
        .store(true, Ordering::Relaxed);
    let locations = app.locations.clone();
    blocking(move || {
        let plan = plan::build(&selection, &locations, &destination, &cancel)
            .map_err(|_| BackupError::Cancelled)?;
        Ok(Summary {
            files: plan.files.len(),
            bytes: plan.bytes,
            estimate: estimate::estimate(&plan, level),
            unreadable: plan.issues.len(),
            previous_backups: plan.previous_backups,
        })
    })
    .await
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle, title: String) -> Result<Option<PathBuf>, Error> {
    blocking(move || {
        app.dialog()
            .file()
            .set_title(title)
            .blocking_pick_folder()
            .map(|p| p.into_path().map_err(|e| Error::new("notAFolder", e)))
            .transpose()
    })
    .await
}

#[tauri::command]
pub async fn check_folder(app: State<'_, App>, path: PathBuf) -> Result<(), Error> {
    let system_root = app.locations.system_root.clone();
    blocking(move || Ok(paths::check_folder(&path, &system_root)?)).await
}

#[tauri::command]
pub async fn inspect_destination(path: PathBuf) -> Result<DestinationInfo, Error> {
    blocking(move || Ok(destination::inspect(&path))).await
}

#[tauri::command]
pub async fn list_archives(folder: PathBuf) -> Result<Vec<ArchiveFile>, Error> {
    blocking(move || destination::archives(&folder).map_err(|e| Error::new("notAFolder", e))).await
}

#[tauri::command]
pub async fn pick_archive(app: AppHandle, folder: PathBuf) -> Result<Option<PathBuf>, Error> {
    blocking(move || {
        app.dialog()
            .file()
            .set_title("Quelle archive ouvrir ?")
            .add_filter("Archives ZIP", &["zip"])
            .set_directory(folder)
            .blocking_pick_file()
            .map(|p| p.into_path().map_err(|e| Error::new("unreadable", e)))
            .transpose()
    })
    .await
}

#[tauri::command]
pub async fn open_archive(app: State<'_, App>, path: PathBuf) -> Result<Contents, Error> {
    let locations = app.locations.clone();
    blocking(move || Ok(restore::open(&path, &locations)?)).await
}

#[tauri::command]
pub fn clean_name(name: String) -> String {
    destination::sanitize_name(&name)
}

#[tauri::command]
pub fn default_name() -> String {
    destination::default_name()
}

/// Held by the one backup or restore that runs. Clears the "running" flag
/// however it ends, panics included.
struct Running(Arc<AtomicBool>);

impl Running {
    fn start(app: &App) -> Result<(Self, Arc<AtomicBool>), Error> {
        if app.running.swap(true, Ordering::Relaxed) {
            return Err(Error::new("busy", "a backup or a restore is already running"));
        }
        app.cancel_job.store(false, Ordering::Relaxed);
        Ok((Self(app.running.clone()), app.cancel_job.clone()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

#[tauri::command]
pub async fn start_backup(
    app: State<'_, App>,
    selection: Selection,
    destination: PathBuf,
    name: String,
    level: Level,
    on_progress: Channel<Progress>,
) -> Result<Report, Error> {
    let (running, cancel) = Running::start(&app)?;
    let locations = app.locations.clone();
    blocking(move || {
        let _running = running;
        let plan = plan::build(&selection, &locations, &destination, &cancel)
            .map_err(|_| BackupError::Cancelled)?;
        let notify = |progress| {
            let _ = on_progress.send(progress);
        };
        let name = destination::sanitize_name(&name);
        Ok(archive::create(plan, &destination, &name, level, &cancel, &notify)?)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeparateFolder {
    folder: PathBuf,
    free_bytes: Option<u64>,
}

/// Where an archive would be restored to, inside `parent` or on the desktop.
#[tauri::command]
pub async fn separate_folder(
    app: State<'_, App>,
    archive: PathBuf,
    parent: Option<PathBuf>,
) -> Result<SeparateFolder, Error> {
    let locations = app.locations.clone();
    blocking(move || {
        let parent = parent.unwrap_or_else(|| locations.desktop.clone());
        let folder = restore::folder_for(&archive, &parent);
        restore::check_separate_folder(&folder, &locations).map_err(refused_target)?;
        Ok(SeparateFolder { folder, free_bytes: destination::free_space(&parent) })
    })
    .await
}

/// Why nothing can be restored to a folder, which is not why it cannot be saved.
fn refused_target(reason: FolderRejection) -> Error {
    match reason {
        FolderRejection::NotAFolder => reason.into(),
        FolderRejection::SystemFolder => Error::new("protectedFolder", reason),
    }
}

/// Where the custom folder called `name` goes when `folder` is chosen for it.
#[tauri::command]
pub async fn place_folder(
    app: State<'_, App>,
    name: String,
    folder: PathBuf,
) -> Result<PathBuf, Error> {
    let locations = app.locations.clone();
    blocking(move || restore::place_in(&folder, &name, &locations).map_err(refused_target)).await
}

/// Compares items with what is on the computer, without writing anything. The
/// result is kept for `start_restore`, which does exactly what it says. When it
/// fails, the previous one still holds.
#[tauri::command]
pub async fn analyse_restore(
    app: State<'_, App>,
    archive: PathBuf,
    items: Vec<usize>,
    in_place: bool,
    places: HashMap<usize, PathBuf>,
    folder: PathBuf,
    on_progress: Channel<Progress>,
) -> Result<Review, Error> {
    let (running, cancel) = Running::start(&app)?;
    let (locations, bin) = (app.locations.clone(), app.bin.clone());
    let analysis = blocking(move || {
        let _running = running;
        let request = Request {
            archive: &archive,
            items: &items,
            in_place,
            places: &places,
            folder: &folder,
            locations: &locations,
            disk: &destination::disk,
            bin: &*bin,
        };
        let notify = |progress| {
            let _ = on_progress.send(progress);
        };
        Ok(restore::analyse(&request, &cancel, &notify)?)
    })
    .await?;
    let review = analysis.review().clone();
    *app.analysis.lock().unwrap() = Some(analysis);
    Ok(review)
}

/// Closes the archive that `analyse_restore` kept open.
#[tauri::command]
pub fn discard_analysis(app: State<'_, App>) {
    *app.analysis.lock().unwrap() = None;
}

/// Waits for [`answer_open`], or for the restore to be cancelled.
fn wait_for_answer(app: &App, cancel: &AtomicBool, question: impl FnOnce()) -> Answer {
    let (sender, answers) = mpsc::channel();
    *app.answer.lock().unwrap() = Some(sender);
    question();
    while !cancel.load(Ordering::Relaxed) {
        if let Ok(answer) = answers.recv_timeout(Duration::from_millis(100)) {
            return answer;
        }
    }
    *app.answer.lock().unwrap() = None;
    Answer::Skip
}

/// Answers what `start_restore` asks through `on_open`.
#[tauri::command]
pub fn answer_open(app: State<'_, App>, answer: Answer) {
    if let Some(waiting) = app.answer.lock().unwrap().take() {
        let _ = waiting.send(answer);
    }
}

/// `on_open` receives the index of the application to close, each time one
/// keeps its data from being replaced.
#[tauri::command]
pub async fn start_restore(
    handle: AppHandle,
    app: State<'_, App>,
    conflicts: Conflicts,
    replace: HashSet<usize>,
    on_progress: Channel<Progress>,
    on_open: Channel<usize>,
) -> Result<restore::Report, Error> {
    let choices = Choices { conflicts, replace };
    let (running, cancel) = Running::start(&app)?;
    let analysis = {
        let mut kept = app.analysis.lock().unwrap();
        let analysis = kept.take().ok_or_else(|| Error::new("internal", "nothing was analysed"))?;
        if let Err(error) = analysis.check_space(&choices, &destination::disk) {
            // Another choice may need less room.
            *kept = Some(analysis);
            return Err(error.into());
        }
        analysis
    };
    let bin = app.bin.clone();
    blocking(move || {
        let _running = running;
        let notify = |progress| {
            let _ = on_progress.send(progress);
        };
        let ask = |application| {
            wait_for_answer(&handle.state::<App>(), &cancel, || {
                let _ = on_open.send(application);
            })
        };
        Ok(analysis.restore(&choices, &*bin, &cancel, &notify, &ask))
    })
    .await
}

/// Stops the backup or the restore that runs.
#[tauri::command]
pub fn cancel_job(app: State<'_, App>) {
    app.cancel_job.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub fn reveal(app: AppHandle, path: PathBuf) -> Result<(), Error> {
    app.opener().reveal_item_in_dir(path).map_err(|e| Error::new("reveal", e))
}

#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}
