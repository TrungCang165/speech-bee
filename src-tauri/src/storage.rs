//! How much room everything the app keeps takes up.

use crate::{
    app_state::SharedState,
    commands::{blocking, explore},
    dubbing::library::{size_of_folder, Library},
    saved::Store,
};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoredKind {
    Reading,
    Transcript,
    Dubbing,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageItem {
    pub kind: StoredKind,
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub bytes: u64,
    /// What removing only the large working files gives back.
    pub freeable_bytes: u64,
    pub problem: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    items: Vec<StorageItem>,
    /// Sound files that no saved reading belongs to, for example after a damaged list was replaced,
    /// or while deleting them can still be undone.
    unlisted_bytes: u64,
    free_bytes: Option<u64>,
    folder: PathBuf,
    notice: Option<String>,
}

fn usage(folder: &Path, store: &Store, library: &Library) -> StorageUsage {
    let mut items = store.stored().unwrap_or_default();
    let listed_bytes = items.iter().filter(|item| item.kind == StoredKind::Reading).map(|item| item.bytes).sum();
    items.extend(library.list().into_iter().map(|dubbing| StorageItem {
        kind: StoredKind::Dubbing,
        name: dubbing.title,
        id: dubbing.id,
        created_at: dubbing.created as i64,
        bytes: dubbing.bytes,
        freeable_bytes: dubbing.freeable,
        problem: dubbing.problem,
    }));
    StorageUsage {
        items,
        unlisted_bytes: size_of_folder(&store.sounds()).saturating_sub(listed_bytes),
        free_bytes: fs4::available_space(folder).ok(),
        folder: folder.to_path_buf(),
        notice: store.notice(),
    }
}

pub async fn storage_usage_core(state: SharedState) -> Result<StorageUsage, String> {
    blocking(move || Ok(usage(&state.data_dir, &state.store, &state.library))).await
}

pub async fn show_data_folder_core(state: SharedState) -> Result<(), String> {
    blocking(move || explore(&state.data_dir, "")).await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn storage_usage(state: tauri::State<'_, SharedState>) -> Result<StorageUsage, String> {
    storage_usage_core(state.inner().clone()).await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub async fn show_data_folder(state: tauri::State<'_, SharedState>) -> Result<(), String> {
    show_data_folder_core(state.inner().clone()).await
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
