use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use svn_core::{ItemStatus, RemoteStatus, UpdateResult};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_specta::Event;

use crate::commands::remote::OperationProgress;
use crate::error::AppError;
use crate::state::{Operations, SessionLogins, WcRegistry};
use crate::watcher::{self, WcWatcher};

/// Updates the working copy to the latest revision, reporting each path on
/// `on_progress`. Cancel with `cancel_operation(operation_id)`; the
/// interrupted working copy is cleaned up before returning.
#[tauri::command]
#[specta::specta]
pub async fn update_working_copy(
    root: String,
    operation_id: String,
    on_progress: Channel<OperationProgress>,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
    operations: State<'_, Operations>,
) -> Result<UpdateResult, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);

    let op = operations.start(&operation_id);
    let mut files = 0u32;
    let mut last_sent = Instant::now() - Duration::from_secs(1);
    let mut on_path = |p: &str| {
        files += 1;
        if last_sent.elapsed() >= Duration::from_millis(100) {
            last_sent = Instant::now();
            let _ = on_progress.send(OperationProgress { files, current: p.to_owned() });
        }
    };

    let result = tokio::select! {
        r = open.wc.update(login.auth(), &mut on_path) => r.map_err(AppError::from),
        _ = op.notify.notified() => Err(AppError::Cancelled),
    };
    drop(op);
    if matches!(result, Err(AppError::Cancelled)) {
        // Killing svn mid-update leaves the working copy locked.
        open.wc.cleanup().await?;
    }
    result
}

/// What the server has changed since the working copy's base revision.
#[tauri::command]
#[specta::specta]
pub async fn check_remote(
    root: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<RemoteStatus, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.check_remote(login.auth()).await?)
}

/// Discards local changes to `paths` (relative to `root`).
#[tauri::command]
#[specta::specta]
pub async fn revert_paths(root: String, paths: Vec<String>, registry: State<'_, WcRegistry>) -> Result<(), AppError> {
    Ok(registry.get(&root)?.wc.revert(&paths).await?)
}

/// Schedules unversioned `paths` for addition.
#[tauri::command]
#[specta::specta]
pub async fn add_paths(root: String, paths: Vec<String>, registry: State<'_, WcRegistry>) -> Result<(), AppError> {
    Ok(registry.get(&root)?.wc.add(&paths).await?)
}

/// Puts the versioned files among `paths` in changelist `name`, or takes
/// them out of their changelist when `name` is null. Returns how many moved.
#[tauri::command]
#[specta::specta]
pub async fn set_changelist(
    root: String,
    paths: Vec<String>,
    name: Option<String>,
    registry: State<'_, WcRegistry>,
) -> Result<u32, AppError> {
    let n = registry.get(&root)?.wc.set_changelist(&paths, name.as_deref()).await?;
    Ok(n as u32)
}

/// Renames or moves `from` to `to` keeping its history (`svn move`).
#[tauri::command]
#[specta::specta]
pub async fn rename_path(root: String, from: String, to: String, registry: State<'_, WcRegistry>) -> Result<(), AppError> {
    Ok(registry.get(&root)?.wc.rename(&from, &to).await?)
}

/// Records a rename done outside svn: `missing` was renamed to `renamed`.
#[tauri::command]
#[specta::specta]
pub async fn repair_move(root: String, missing: String, renamed: String, registry: State<'_, WcRegistry>) -> Result<(), AppError> {
    Ok(registry.get(&root)?.wc.repair_move(&missing, &renamed).await?)
}

/// Moves `paths` to the Trash and schedules the versioned ones for deletion
/// from the repository. Unversioned paths only go to the Trash.
#[tauri::command]
#[specta::specta]
pub async fn delete_paths(root: String, paths: Vec<String>, registry: State<'_, WcRegistry>) -> Result<(), AppError> {
    let open = registry.get(&root)?;
    let status = open.wc.status().await?;
    let unversioned = |p: &String| status.iter().any(|s| &s.path == p && s.item == ItemStatus::Unversioned);

    let mut on_disk = Vec::new();
    for p in &paths {
        let abs = open.wc.path_of(p)?;
        if abs.symlink_metadata().is_ok() {
            on_disk.push(abs);
        }
    }
    if !on_disk.is_empty() {
        move_to_trash(on_disk).await?;
    }

    let versioned: Vec<String> = paths.iter().filter(|p| !unversioned(p)).cloned().collect();
    Ok(open.wc.delete(&versioned).await?)
}

pub(crate) async fn move_to_trash(paths: Vec<std::path::PathBuf>) -> Result<(), AppError> {
    tokio::task::spawn_blocking(move || {
        let mut ctx = trash::TrashContext::default();
        #[cfg(target_os = "macos")]
        {
            use trash::macos::{DeleteMethod, TrashContextExtMacos};
            // The Finder method needs an automation permission prompt.
            ctx.set_delete_method(DeleteMethod::NsFileManager);
        }
        ctx.delete_all(&paths)
    })
    .await
    .map_err(|e| AppError::Internal { message: e.to_string() })?
    .map_err(|e| AppError::Internal { message: format!("could not move to the Trash: {e}") })
}

/// Adds `path` (or `*.ext` with `by_extension`) to its folder's svn:ignore.
/// Returns the folder whose property changed (`""` for the root).
#[tauri::command]
#[specta::specta]
pub async fn ignore_path(
    root: String,
    path: String,
    by_extension: bool,
    registry: State<'_, WcRegistry>,
) -> Result<String, AppError> {
    Ok(registry.get(&root)?.wc.ignore(&path, by_extension).await?)
}

/// `svn cleanup`: releases stale locks left by an interrupted operation.
#[tauri::command]
#[specta::specta]
pub async fn cleanup(root: String, registry: State<'_, WcRegistry>) -> Result<(), AppError> {
    Ok(registry.get(&root)?.wc.cleanup().await?)
}

/// Sent when files in the watched working copy change outside the app.
#[derive(Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct WorkingCopyChanged {
    pub root: String,
}

/// Watches `root` for outside changes (replacing any previous watch) and
/// emits `WorkingCopyChanged`.
#[tauri::command]
#[specta::specta]
pub async fn watch_working_copy(
    root: String,
    app: AppHandle,
    registry: State<'_, WcRegistry>,
    watcher: State<'_, WcWatcher>,
) -> Result<(), AppError> {
    if watcher.is_watching(Path::new(&root)) {
        return Ok(());
    }
    let open = registry.get(&root)?;
    let busy = open.clone();
    let event = WorkingCopyChanged { root: root.clone() };
    let watch = watcher::watch(Path::new(&root), move || busy.wc.is_busy(), move || {
        let _ = event.emit(&app);
    })
    .map_err(|e| AppError::Internal { message: format!("could not watch the folder: {e}") })?;
    watcher.replace(watch);
    Ok(())
}
