use std::time::{Duration, Instant};

use svn_core::{
    BranchKind, BranchList, LogEntry, MergeCandidate, MergeResult, UpdateResult, detect_layout, repo_url, validate_branch_name,
};
use tauri::State;
use tauri::ipc::Channel;

use crate::bookmarks::BookmarkStore;
use crate::commands::remote::OperationProgress;
use crate::commands::working_copy::bookmark_for;
use crate::error::AppError;
use crate::state::{Operations, SessionLogins, WcRegistry};

/// Trunk, branches and tags of the working copy's project.
#[tauri::command]
#[specta::specta]
pub async fn list_branches(
    root: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<BranchList, AppError> {
    let open = registry.get(&root)?;
    let info = open.wc.info().await?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.svn().list_branches(&info.repository_root, &info.relative_url, login.auth()).await?)
}

/// Sends at most one progress message per 100ms.
fn throttled(channel: &Channel<OperationProgress>) -> impl FnMut(&str) + Send + '_ {
    let mut files = 0u32;
    let mut last = Instant::now() - Duration::from_secs(1);
    move |p: &str| {
        files += 1;
        if last.elapsed() >= Duration::from_millis(100) {
            last = Instant::now();
            let _ = channel.send(OperationProgress { files, current: p.to_owned() });
        }
    }
}

/// Switches the working copy to `url` (trunk, a branch or a tag) and
/// updates its repository-list entry. Cancel with `cancel_operation`.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn switch_branch(
    root: String,
    url: String,
    operation_id: String,
    on_progress: Channel<OperationProgress>,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
    operations: State<'_, Operations>,
    bookmarks: State<'_, BookmarkStore>,
) -> Result<UpdateResult, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    let op = operations.start(&operation_id);
    let mut on_path = throttled(&on_progress);
    let result = tokio::select! {
        r = open.wc.switch(&url, login.auth(), &mut on_path) => r.map_err(AppError::from),
        _ = op.notify.notified() => Err(AppError::Cancelled),
    };
    drop(op);
    if matches!(result, Err(AppError::Cancelled)) {
        open.wc.cleanup().await?;
    }
    let result = result?;
    bookmarks.touch(bookmark_for(&open.wc.info().await?))?;
    Ok(result)
}

/// Creates branch or tag `name` from the trunk/branch the working copy is
/// on: at the working copy's revision, or the latest one. Uncommitted local
/// changes are not part of it. Returns the new revision.
#[tauri::command]
#[specta::specta]
pub async fn create_branch(
    root: String,
    kind: BranchKind,
    name: String,
    from_working_revision: bool,
    message: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<Option<u32>, AppError> {
    if kind == BranchKind::Trunk {
        return Err(AppError::InvalidInput { message: "choose a branch or a tag".into() });
    }
    validate_branch_name(&name)?;
    if message.trim().is_empty() {
        return Err(AppError::InvalidInput { message: "message is empty".into() });
    }
    let open = registry.get(&root)?;
    let info = open.wc.info().await?;
    let layout = detect_layout(&info.relative_url)
        .ok_or_else(|| AppError::InvalidInput { message: "not in a trunk/branches/tags layout".into() })?;
    let source = repo_url(&info.repository_root, &layout.item_path(layout.kind, &layout.name));
    let dest = repo_url(&info.repository_root, &layout.item_path(kind, &name));
    let revision = from_working_revision.then_some(info.revision);
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.svn().create_copy(&source, revision, &dest, &message, login.auth()).await?)
}

/// Deletes branch or tag `name` of the working copy's project on the server
/// (one commit; it stays in the history). Trunk and the branch the working
/// copy is on cannot be deleted. Returns the new revision.
#[tauri::command]
#[specta::specta]
pub async fn delete_branch(
    root: String,
    kind: BranchKind,
    name: String,
    message: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<Option<u32>, AppError> {
    if kind == BranchKind::Trunk {
        return Err(AppError::InvalidInput { message: "trunk cannot be deleted".into() });
    }
    validate_branch_name(&name)?;
    if message.trim().is_empty() {
        return Err(AppError::InvalidInput { message: "message is empty".into() });
    }
    let open = registry.get(&root)?;
    let info = open.wc.info().await?;
    let layout = detect_layout(&info.relative_url)
        .ok_or_else(|| AppError::InvalidInput { message: "not in a trunk/branches/tags layout".into() })?;
    if layout.kind == kind && layout.name == name {
        return Err(AppError::InvalidInput { message: "the working copy is on this branch; switch away first".into() });
    }
    let url = repo_url(&info.repository_root, &layout.item_path(kind, &name));
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.svn().delete_url(&url, &message, login.auth()).await?)
}

/// Revisions of `source_url` that a merge into the working copy would bring
/// in, newest first, with their log.
#[tauri::command]
#[specta::specta]
pub async fn merge_preview(
    root: String,
    source_url: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<Vec<MergeCandidate>, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.merge_candidates(&source_url, login.auth()).await?)
}

/// Merges `source_url` into the working copy (which must have no local
/// changes; it is updated first): everything not merged yet, or only
/// `revisions`. The result still has to be committed.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn merge_branch(
    root: String,
    source_url: String,
    revisions: Option<Vec<u32>>,
    operation_id: String,
    on_progress: Channel<OperationProgress>,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
    operations: State<'_, Operations>,
) -> Result<MergeResult, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    let op = operations.start(&operation_id);
    let mut on_path = throttled(&on_progress);
    let result = tokio::select! {
        r = open.wc.merge(&source_url, revisions.as_deref(), login.auth(), &mut on_path) => r.map_err(AppError::from),
        _ = op.notify.notified() => Err(AppError::Cancelled),
    };
    drop(op);
    if matches!(result, Err(AppError::Cancelled)) {
        open.wc.cleanup().await?;
    }
    result
}

/// Undoes `revision` in the working copy (a reverse merge; no local changes
/// allowed, updated first). The result still has to be committed.
#[tauri::command]
#[specta::specta]
pub async fn revert_revision(
    root: String,
    revision: u32,
    operation_id: String,
    on_progress: Channel<OperationProgress>,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
    operations: State<'_, Operations>,
) -> Result<MergeResult, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    let op = operations.start(&operation_id);
    let mut on_path = throttled(&on_progress);
    let result = tokio::select! {
        r = open.wc.revert_revision(revision, login.auth(), &mut on_path) => r.map_err(AppError::from),
        _ = op.notify.notified() => Err(AppError::Cancelled),
    };
    drop(op);
    if matches!(result, Err(AppError::Cancelled)) {
        open.wc.cleanup().await?;
    }
    result
}

/// Revisions that `revision` merged in (empty if it merged nothing).
#[tauri::command]
#[specta::specta]
pub async fn get_merged_revisions(
    root: String,
    revision: u32,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<Vec<LogEntry>, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.merged_revisions(revision, login.auth()).await?)
}
