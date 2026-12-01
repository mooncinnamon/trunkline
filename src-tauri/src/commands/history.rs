use svn_core::{Blame, ChangedPath, FileDiff, LogPage, LogQuery};
use tauri::State;

use crate::error::AppError;
use crate::state::{SessionLogins, WcRegistry};

/// Upper bound on one page, so a bad request cannot ask for the whole history at once.
const MAX_PAGE: u32 = 1000;

/// One page of the working copy's history, newest first. `start` is the
/// previous page's `nextStart` (or null for the newest). With `search`, only
/// matching entries come back, and `scanned` says how many were examined.
#[tauri::command]
#[specta::specta]
pub async fn get_log(
    root: String,
    start: Option<u32>,
    limit: u32,
    search: Option<String>,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<LogPage, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    let query = LogQuery { start, limit: limit.clamp(1, MAX_PAGE), search: search.as_deref() };
    Ok(open.wc.log(&query, login.auth()).await?)
}

/// What `revision` changed in one file from that revision's changed paths.
#[tauri::command]
#[specta::specta]
pub async fn get_revision_diff(
    root: String,
    revision: u32,
    change: ChangedPath,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<FileDiff, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.svn().revision_diff(&open.repository_root, &change.path, revision, &change, login.auth()).await?)
}

/// Who last changed each line of a working-copy file (local edits included).
#[tauri::command]
#[specta::specta]
pub async fn blame_file(
    root: String,
    path: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<Blame, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.blame(&path, login.auth()).await?)
}

/// Blame of repository path `path` (from a log entry) as of `revision`.
#[tauri::command]
#[specta::specta]
pub async fn blame_at_revision(
    root: String,
    path: String,
    revision: u32,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<Blame, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.svn().blame_at(&open.repository_root, &path, revision, login.auth()).await?)
}
