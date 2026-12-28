//! Anything that could not be read, and why. Issues never abort a backup, but
//! they are always reported: a backup with issues is not a complete backup.

use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// Another program holds the file open exclusively.
    Locked,
    AccessDenied,
    /// The file disappeared between the scan and the read.
    Vanished,
    /// A cloud placeholder (OneDrive…) that could not be downloaded.
    CloudUnavailable,
    Other,
}

#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    /// Index of the item it belongs to, in the plan and in the manifest.
    pub item: usize,
    pub path: PathBuf,
    pub reason: Reason,
    pub detail: String,
}

impl Issue {
    pub fn from_io(item: usize, path: &Path, error: &io::Error) -> Self {
        // Win32 codes: 32/33 sharing and lock violations, 358..=404 cloud files.
        let reason = match (error.raw_os_error(), error.kind()) {
            (Some(32 | 33), _) => Reason::Locked,
            (Some(358..=404), _) => Reason::CloudUnavailable,
            (_, io::ErrorKind::PermissionDenied) => Reason::AccessDenied,
            (_, io::ErrorKind::NotFound) => Reason::Vanished,
            _ => Reason::Other,
        };
        Self { item, path: path.to_path_buf(), reason, detail: error.to_string() }
    }
}
