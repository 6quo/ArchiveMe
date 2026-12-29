#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use archiveme_core::{
    catalog::Locations,
    recycle::{FolderBin, RecycleBin, WindowsBin},
    restore::{Analysis, Answer},
};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
};
use tauri::{Emitter, Manager, WindowEvent};

pub struct App {
    locations: Locations,
    settings_file: PathBuf,
    /// Set while a backup or a restore runs; at most one does.
    running: Arc<AtomicBool>,
    cancel_job: Arc<AtomicBool>,
    /// Cancels the summary being computed when a newer one is requested.
    cancel_summary: Mutex<Arc<AtomicBool>>,
    /// The restore being reviewed.
    analysis: Mutex<Option<Analysis>>,
    /// Takes the answer of the person while a restore waits for an application
    /// to be closed. Used once, so that a second click answers nothing else.
    answer: Mutex<Option<Sender<Answer>>>,
    /// Where files that a restore replaces go.
    bin: Arc<dyn RecycleBin>,
}

/// Debug builds can run against a throwaway profile instead of the real one.
fn test_home() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        std::env::var_os("ARCHIVEME_HOME").map(PathBuf::from)
    } else {
        None
    }
}

fn main() {
    let home = test_home();
    let mut builder = tauri::Builder::default();
    if home.is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            let (locations, config) = match &home {
                Some(home) => (Locations::under(home), home.join("config")),
                None => (
                    Locations::from_system().ok_or("cannot locate the user profile")?,
                    app.path().app_config_dir()?,
                ),
            };
            // Tests must not fill the Recycle Bin of whoever runs them.
            let bin: Arc<dyn RecycleBin> = match &home {
                Some(home) => Arc::new(FolderBin(home.join("Recycled"))),
                None => Arc::new(WindowsBin),
            };
            app.manage(App {
                locations,
                settings_file: config.join("settings.json"),
                running: Arc::default(),
                cancel_job: Arc::default(),
                cancel_summary: Mutex::default(),
                analysis: Mutex::default(),
                answer: Mutex::default(),
                bin,
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing now would silently cut the work short: let the UI ask first.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<App>().running.load(Ordering::Relaxed)
            {
                api.prevent_close();
                let _ = window.emit("close-requested", ());
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::load,
            commands::save_settings,
            commands::measure,
            commands::summarize,
            commands::pick_folder,
            commands::check_folder,
            commands::inspect_destination,
            commands::list_archives,
            commands::pick_archive,
            commands::open_archive,
            commands::clean_name,
            commands::default_name,
            commands::start_backup,
            commands::separate_folder,
            commands::place_folder,
            commands::analyse_restore,
            commands::discard_analysis,
            commands::start_restore,
            commands::answer_open,
            commands::cancel_job,
            commands::reveal,
            commands::quit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ArchiveMe");
}
