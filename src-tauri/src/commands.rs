//! The boundary with the UI: translates calls to `archiveme_core`, which does
//! all the work, and moves that work off the main thread.

use crate::App;
use archiveme_core::{
    archive::{self, BackupError, Level, Progress, Report},
    catalog::{Category, PRESETS},
    destination::{self, DestinationInfo},
    estimate::{self, Estimate},
    paths::{self, FolderRejection},
    plan::{self, Selection},
    settings::Settings,
};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, State, ipc::Channel};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// The UI words its own message from `kind`; `detail` is for diagnosis.
#[derive(Debug, Serialize)]
pub struct Error {
    kind: &'static str,
    detail: String,
}

impl Error {
    fn new(kind: &'static str, detail: impl ToString) -> Self {
        Self { kind, detail: detail.to_string() }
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

#[tauri::command]
pub async fn load(app: State<'_, App>) -> Result<Startup, Error> {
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
pub fn clean_name(name: String) -> String {
    destination::sanitize_name(&name)
}

#[tauri::command]
pub fn default_name() -> String {
    destination::default_name()
}

/// Clears the "running" flag however the backup ends, panics included.
struct Running(Arc<AtomicBool>);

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
    if app.running.swap(true, Ordering::Relaxed) {
        return Err(Error::new("busy", "a backup is already running"));
    }
    let running = Running(app.running.clone());
    let cancel = app.cancel_backup.clone();
    cancel.store(false, Ordering::Relaxed);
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

#[tauri::command]
pub fn cancel_backup(app: State<'_, App>) {
    app.cancel_backup.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub fn reveal(app: AppHandle, path: PathBuf) -> Result<(), Error> {
    app.opener().reveal_item_in_dir(path).map_err(|e| Error::new("reveal", e))
}

#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}
