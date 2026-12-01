//! Data returned to callers. Serialized for the app's IPC layer; the optional
//! `specta` feature lets the app generate matching TypeScript types.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct WorkingCopyInfo {
    /// Absolute path of the working copy root.
    pub root: String,
    pub url: String,
    pub repository_root: String,
    /// URL relative to the repository root, e.g. `^/trunk`.
    pub relative_url: String,
    pub revision: u32,
}

/// svn's `item` status of a path.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ItemStatus {
    Normal,
    Modified,
    Added,
    Deleted,
    Replaced,
    Conflicted,
    Missing,
    Unversioned,
    Obstructed,
    Incomplete,
    Merged,
    External,
    Ignored,
    None,
    Unknown,
}

impl ItemStatus {
    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "normal" => Self::Normal,
            "modified" => Self::Modified,
            "added" => Self::Added,
            "deleted" => Self::Deleted,
            "replaced" => Self::Replaced,
            "conflicted" => Self::Conflicted,
            "missing" => Self::Missing,
            "unversioned" => Self::Unversioned,
            "obstructed" => Self::Obstructed,
            "incomplete" => Self::Incomplete,
            "merged" => Self::Merged,
            "external" => Self::External,
            "ignored" => Self::Ignored,
            "none" => Self::None,
            _ => Self::Unknown,
        }
    }
}

/// svn's `props` status of a path.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum PropStatus {
    None,
    Normal,
    Modified,
    Conflicted,
}

impl PropStatus {
    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "normal" => Self::Normal,
            "modified" => Self::Modified,
            "conflicted" => Self::Conflicted,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct FileStatus {
    /// Path relative to the working copy root, `/`-separated.
    pub path: String,
    pub item: ItemStatus,
    pub props: PropStatus,
    pub tree_conflicted: bool,
    pub is_dir: bool,
    /// The svn changelist the path is in, if any.
    pub changelist: Option<String>,
    /// For the new side of a move (`svn move`): where it was moved from.
    pub moved_from: Option<String>,
    /// For the old side of a move: where it was moved to.
    pub moved_to: Option<String>,
}

impl FileStatus {
    /// The other side of a move, which svn requires to be committed or
    /// reverted together with this path.
    pub fn move_partner(&self) -> Option<&str> {
        self.moved_from.as_deref().or(self.moved_to.as_deref())
    }
}

impl FileStatus {
    /// Whether this path can be included in a commit as-is.
    pub fn is_committable(&self) -> bool {
        !self.tree_conflicted
            && self.props != PropStatus::Conflicted
            && !matches!(self.item, ItemStatus::Conflicted | ItemStatus::Obstructed | ItemStatus::Incomplete)
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file`
    NoNewline,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    pub hunks: Vec<DiffHunk>,
    pub binary: bool,
    /// The diff was cut off at the size limit.
    pub truncated: bool,
    pub has_property_changes: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CommitResult {
    /// `None` when there was nothing to commit.
    pub revision: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct UpdateResult {
    /// Revision the working copy is now at.
    pub revision: Option<u32>,
    /// Paths added, deleted, updated or merged by the update.
    pub changed: u32,
    /// Paths that were missing locally and were restored from the base.
    pub restored: u32,
    /// Paths left in conflict (text, property or tree).
    pub conflicts: Vec<String>,
    /// Tree conflicts svn resolved by following a rename on one side (the
    /// change went to the renamed path). Not in `conflicts`.
    pub moves_followed: Vec<String>,
}

/// One path the server has changed since the working copy's base.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RemoteChange {
    pub path: String,
    /// What the server did: `modified`, `added`, `deleted` or `replaced`.
    pub remote: ItemStatus,
    pub remote_props: bool,
    /// The local state, so the UI can flag paths changed on both sides.
    pub local: ItemStatus,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    /// The server's latest revision at the time of the check.
    pub head_revision: Option<u32>,
    pub changes: Vec<RemoteChange>,
}
