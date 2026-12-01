use tauri::State;

use crate::bookmarks::{BookmarkStore, RepositoryBookmark};
use crate::error::AppError;

#[tauri::command]
#[specta::specta]
pub fn list_repositories(store: State<'_, BookmarkStore>) -> Result<Vec<RepositoryBookmark>, AppError> {
    store.list()
}

/// Removes a repository from the list. Files on disk are not touched.
#[tauri::command]
#[specta::specta]
pub fn remove_repository(root: String, store: State<'_, BookmarkStore>) -> Result<(), AppError> {
    store.remove(&root)
}
