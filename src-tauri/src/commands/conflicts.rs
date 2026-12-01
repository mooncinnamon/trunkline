use std::path::Path;

use svn_core::{Conflict, ConflictKind, FileDiff, ResolveChoice};
use tauri::State;

use crate::error::AppError;
use crate::merge_tools::{self, MergeFiles, MergeTool};
use crate::commands::wc_ops::move_to_trash;
use crate::state::{SessionLogins, WcRegistry};

/// Conflicts on `path` (relative to `root`): text, property and/or tree.
#[tauri::command]
#[specta::specta]
pub async fn get_conflicts(root: String, path: String, registry: State<'_, WcRegistry>) -> Result<Vec<Conflict>, AppError> {
    Ok(registry.get(&root)?.wc.conflicts(&path).await?)
}

/// Resolves the conflicts on `path`. `Working` fails with
/// `conflictMarkersRemain` while markers are left, unless `force`. Returns
/// whether the path is free of conflicts (`followMove` leaves it when svn
/// finds no rename). Tree conflict choices may contact the server.
#[tauri::command]
#[specta::specta]
pub async fn resolve_conflict(
    root: String,
    path: String,
    choice: ResolveChoice,
    force: bool,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<bool, AppError> {
    let open = registry.get(&root)?;
    if choice == ResolveChoice::AcceptDeletion {
        // Local edits go with it: keep them recoverable in the Trash.
        let abs = open.wc.path_of(&path)?;
        if abs.symlink_metadata().is_ok() {
            move_to_trash(vec![abs]).await?;
        }
    }
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.resolve_conflict(&path, choice, force, login.auth()).await?)
}

/// What the incoming side changed in `path`, which is gone here (tree
/// conflict "local missing, incoming edit"), to apply by hand.
#[tauri::command]
#[specta::specta]
pub async fn get_incoming_diff(
    root: String,
    path: String,
    registry: State<'_, WcRegistry>,
    logins: State<'_, SessionLogins>,
) -> Result<FileDiff, AppError> {
    let open = registry.get(&root)?;
    let login = logins.for_url(&open.repository_root);
    Ok(open.wc.incoming_diff(&path, login.auth()).await?)
}

/// Merge tools installed on this Mac.
#[tauri::command]
#[specta::specta]
pub fn list_merge_tools() -> Vec<MergeTool> {
    merge_tools::available()
}

/// Opens the text conflict on `path` in merge tool `tool_id`. The tool
/// writes its result into the file; the user then marks it resolved.
#[tauri::command]
#[specta::specta]
pub async fn open_merge_tool(
    root: String,
    path: String,
    tool_id: String,
    registry: State<'_, WcRegistry>,
) -> Result<(), AppError> {
    let open = registry.get(&root)?;
    let conflicts = open.wc.conflicts(&path).await?;
    let text = conflicts
        .iter()
        .find(|c| c.kind == ConflictKind::Text && !c.binary)
        .ok_or_else(|| AppError::InvalidInput { message: format!("{path} has no text conflict to merge") })?;
    let (Some(base), Some(mine), Some(theirs)) = (&text.base_file, &text.mine_file, &text.theirs_file) else {
        return Err(AppError::InvalidInput { message: "svn did not report the conflict's files".into() });
    };
    let merged = open.wc.path_of(&path)?;
    let files = MergeFiles { base: Path::new(base), mine: Path::new(mine), theirs: Path::new(theirs), merged: &merged };
    let (program, args) = merge_tools::command_for(&tool_id, &files)
        .ok_or_else(|| AppError::InvalidInput { message: format!("merge tool {tool_id} is not installed") })?;
    merge_tools::launch(&program, &args)
        .map_err(|e| AppError::Internal { message: format!("could not start the merge tool: {e}") })
}
