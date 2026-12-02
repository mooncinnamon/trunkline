use std::path::Path;

use svn_core::{CommitResult, FileDiff, FileStatus, Svn, WorkingCopy, WorkingCopyInfo};
use tauri::State;

use crate::bookmarks::{BookmarkStore, RepositoryBookmark};
use crate::error::AppError;
use crate::settings::SettingsStore;
use crate::state::{OpenWc, Operations, SessionLogins, WcRegistry};

/// Folder given on the command line (`open -a "Trunkline" --args <path>`),
/// which the window opens instead of the start screen.
#[tauri::command]
#[specta::specta]
pub fn get_launch_path() -> Option<String> {
    std::env::args().nth(1).filter(|a| !a.starts_with('-'))
}

/// Whether any svn command is running, so restarting the app (to finish an
/// update) would interrupt it.
#[tauri::command]
#[specta::specta]
pub fn is_svn_busy(registry: State<'_, WcRegistry>, operations: State<'_, Operations>) -> bool {
    registry.any_busy() || operations.any_running()
}

/// Opens the working copy containing `path`, registers it and puts it at the
/// top of the repository list. Returns the info whose `root` the other
/// commands take.
#[tauri::command]
#[specta::specta]
pub async fn open_working_copy(
    path: String,
    registry: State<'_, WcRegistry>,
    bookmarks: State<'_, BookmarkStore>,
    settings: State<'_, SettingsStore>,
) -> Result<WorkingCopyInfo, AppError> {
    let svn = settings.svn()?;
    let info = register(&svn, Path::new(&path), &registry).await?;
    bookmarks.touch(bookmark_for(&info))?;
    Ok(info)
}

pub async fn register(svn: &Svn, path: &Path, registry: &WcRegistry) -> Result<WorkingCopyInfo, AppError> {
    let (wc, info) = WorkingCopy::open(svn.clone(), path).await?;
    registry.insert(info.root.clone(), OpenWc { wc, repository_root: info.repository_root.clone() });
    Ok(info)
}

pub fn bookmark_for(info: &WorkingCopyInfo) -> RepositoryBookmark {
    RepositoryBookmark {
        root: info.root.clone(),
        name: Path::new(&info.root).file_name().map_or_else(|| info.root.clone(), |n| n.to_string_lossy().into_owned()),
        url: info.url.clone(),
        relative_url: info.relative_url.clone(),
        exists: true,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_working_copy_info(root: String, registry: State<'_, WcRegistry>) -> Result<WorkingCopyInfo, AppError> {
    Ok(registry.get(&root)?.wc.info().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_status(root: String, registry: State<'_, WcRegistry>) -> Result<Vec<FileStatus>, AppError> {
    Ok(registry.get(&root)?.wc.status().await?)
}

/// `path` is relative to `root`.
#[tauri::command]
#[specta::specta]
pub async fn get_diff(root: String, path: String, registry: State<'_, WcRegistry>) -> Result<FileDiff, AppError> {
    Ok(registry.get(&root)?.wc.diff(&path).await?)
}

/// Commits exactly `paths` (relative to `root`). The change reaches the
/// server immediately; there is no separate push step in svn.
#[tauri::command]
#[specta::specta]
pub async fn commit(
    root: String,
    paths: Vec<String>,
    message: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<CommitResult, AppError> {
    if paths.is_empty() {
        return Err(AppError::InvalidInput { message: "no files selected".into() });
    }
    if message.trim().is_empty() {
        return Err(AppError::InvalidInput { message: "commit message is empty".into() });
    }
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.commit(&paths, &message, login.auth()).await?)
}
