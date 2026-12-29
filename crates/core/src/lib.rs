//! ArchiveMe's domain logic, free of any UI or Tauri dependency.
//!
//! The flow is `Selection` → [`plan::Plan`] (what will be archived) →
//! [`archive::create`] (the ZIP on disk and an honest [`archive::Report`]).

pub mod archive;
pub mod catalog;
pub mod destination;
pub mod estimate;
mod exchange;
mod extract;
pub mod issue;
mod origin;
pub mod paths;
pub mod plan;
pub mod recycle;
pub mod restore;
pub mod settings;
