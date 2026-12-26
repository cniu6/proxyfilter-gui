//! Programs in a folder of the computer that runs the program.

use crate::remote;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProgramFile {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub helpers: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Scan {
    pub programs: Vec<ProgramFile>,
    pub truncated: bool,
    pub unreadable: usize,
}

pub(crate) fn inspect(path: &Path) -> Option<ProgramFile> {
    remote::get("inspect_program", json!(path))
}

pub(crate) fn scan(folder: &Path, _: &AtomicBool) -> io::Result<Scan> {
    remote::call("scan_programs", json!(folder)).map_err(super::failed)
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Listing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    pub truncated: bool,
}

/// One folder of the computer that runs the program.
pub(crate) fn list(folder: Option<&Path>) -> anyhow::Result<Listing> {
    remote::call("list_folder", json!([folder]))
}
