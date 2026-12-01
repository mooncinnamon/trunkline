//! Conflict details and resolution.

use serde::{Deserialize, Serialize};

use crate::model::{FileDiff, ItemStatus};
use crate::parse::diff;
use crate::working_copy::peg_safe;
use crate::{Auth, RunOptions, SvnError, WorkingCopy, repo_url, xml};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ConflictKind {
    /// File contents (`C` in the first status column).
    Text,
    /// Properties (`C` in the second column). Details are in `prop_reject_text`.
    Property,
    /// The path itself: e.g. edited here but deleted on the server.
    Tree,
}

/// How to resolve a conflict (`svn resolve --accept …`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ResolveChoice {
    /// Keep the file as it is now (after editing it or using a merge tool).
    Working,
    /// Mine where the two sides conflict; incoming changes elsewhere are kept.
    MineConflict,
    /// Theirs where the two sides conflict; my changes elsewhere are kept.
    TheirsConflict,
    /// My whole version; every incoming change to the file is dropped.
    MineFull,
    /// Their whole version; every local change to the file is dropped. For a
    /// tree conflict where both sides added the file: the incoming file
    /// replaces mine.
    TheirsFull,
    /// Tree conflict: let svn look for a rename on the other side and apply
    /// the change to the renamed path (svn's own resolver). Leaves the
    /// conflict if svn finds no move.
    FollowMove,
    /// Tree conflict: the incoming side deleted the path; delete it here too,
    /// local edits included.
    AcceptDeletion,
}

impl ResolveChoice {
    fn svn_arg(self) -> &'static str {
        match self {
            Self::Working | Self::AcceptDeletion => "working",
            Self::MineConflict => "mine-conflict",
            Self::TheirsConflict => "theirs-conflict",
            Self::MineFull => "mine-full",
            Self::TheirsFull => "theirs-full",
            // Not passed to --accept (see resolve_conflict).
            Self::FollowMove => "",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub kind: ConflictKind,
    /// `update`, `switch` or `merge`.
    pub operation: String,
    /// Revision of the common ancestor (`source-left`).
    pub left_revision: Option<u32>,
    /// Revision of the incoming side (`source-right`).
    pub right_revision: Option<u32>,
    /// Text conflict on a file svn cannot merge line by line.
    pub binary: bool,
    /// Absolute paths of the three inputs of a text conflict. The conflicted
    /// file itself is the merge result.
    pub base_file: Option<String>,
    pub mine_file: Option<String>,
    pub theirs_file: Option<String>,
    /// Contents of the `.prej` file for a property conflict.
    pub prop_reject_text: Option<String>,
    /// Tree conflicts: what the update/merge tried (`edit`, `delete`, `add`,
    /// `replace`) and what had happened locally (`edit`, `delete`, `missing`,
    /// `obstructed`, `add`, `moved-away`, …).
    pub tree_action: Option<String>,
    pub tree_reason: Option<String>,
    /// Tree conflicts: `file`, `dir` or `none` (the path is gone locally).
    pub victim_kind: Option<String>,
    /// Tree conflicts: the path on each side as `url@revision`, when that
    /// side has it (an incoming deletion has no right side).
    pub left_url: Option<String>,
    pub incoming_url: Option<String>,
    /// Choices svn accepts for this conflict, the suggested one first.
    pub choices: Vec<ResolveChoice>,
}

impl WorkingCopy {
    /// All conflicts on `path` (a file can have a text and a property
    /// conflict at once). Empty when it is not conflicted.
    pub async fn conflicts(&self, path: &str) -> Result<Vec<Conflict>, SvnError> {
        self.resolve_or_root(path)?;
        let _guard = self.lock.lock().await;
        let out = self.run(&["info", "--xml", "--", &peg_safe(path)]).await?;
        let mut list = parse_conflicts(&out.stdout)?;
        for c in &mut list {
            if let Some(prej) = c.prop_reject_text.take() {
                // parse_conflicts stores the .prej path here; read its contents.
                c.prop_reject_text = std::fs::read(&prej).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
            }
        }
        Ok(list)
    }

    /// Resolves every conflict on `path` with `choice`. `Working` on a file
    /// that still has conflict markers is refused unless `force`. Returns
    /// whether `path` is free of conflicts afterwards: `FollowMove` leaves
    /// the conflict when svn finds no rename. Tree conflict choices may
    /// contact the server (history search, incoming file), hence `auth`.
    pub async fn resolve_conflict(&self, path: &str, choice: ResolveChoice, force: bool, auth: Auth<'_>) -> Result<bool, SvnError> {
        let abs = self.resolve_or_root(path)?;
        let _guard = self.lock.lock().await;
        if choice == ResolveChoice::Working && !force && abs.is_file() && has_conflict_markers(&std::fs::read(&abs)?) {
            return Err(SvnError::ConflictMarkersRemain { path: path.to_owned() });
        }
        let target = peg_safe(path);
        let opts = || RunOptions { cwd: Some(&self.root), auth };
        match choice {
            ResolveChoice::FollowMove => {
                self.follow_moves_unlocked(&[path.to_owned()], auth).await?;
            }
            ResolveChoice::TheirsFull if self.is_tree_conflicted(path).await? => {
                // Both sides added the file: the incoming one replaces mine.
                // `svn export` writes the bytes itself (stdout is decoded as text).
                let c = self.tree_conflict_unlocked(path).await?;
                let url = c.incoming_url.filter(|_| c.victim_kind.as_deref() == Some("file")).ok_or(SvnError::InvalidPath {
                    path: path.to_owned(),
                    reason: "has no incoming file to use",
                })?;
                let dest = abs.to_string_lossy().into_owned();
                self.svn.run_with(["export", "--force", "--", url.as_str(), dest.as_str()], opts()).await?;
                self.run(&["resolve", "--accept", "working", "--", &target]).await?;
            }
            ResolveChoice::AcceptDeletion => {
                self.run(&["resolve", "--accept", "working", "--", &target]).await?;
                self.run(&["delete", "--force", "--", &target]).await?;
            }
            _ => {
                self.run(&["resolve", "--accept", choice.svn_arg(), "--", &target]).await?;
            }
        }
        Ok(!self.has_conflict_unlocked(path).await?)
    }

    /// What the incoming side changed in a path that is gone here (a tree
    /// conflict "local missing, incoming edit"), so it can be applied by hand.
    pub async fn incoming_diff(&self, path: &str, auth: Auth<'_>) -> Result<FileDiff, SvnError> {
        self.resolve_or_root(path)?;
        let _guard = self.lock.lock().await;
        let c = self.tree_conflict_unlocked(path).await?;
        let (Some(left), Some(right)) = (c.left_url, c.incoming_url) else {
            return Err(SvnError::InvalidPath { path: path.to_owned(), reason: "has no incoming change to show" });
        };
        let out = self
            .svn
            .run_with(["diff", "--internal-diff", "--", left.as_str(), right.as_str()], RunOptions { cwd: None, auth })
            .await?;
        Ok(diff::parse_unified(path, &out.stdout))
    }

    /// Runs svn's own tree conflict resolver on each of `paths` that has a
    /// tree conflict: where the conflict comes from a rename on one side, it
    /// applies the change to the renamed path (what svn does when it may
    /// ask). Other conflicts are left. Returns the paths it resolved. The
    /// caller holds the working-copy lock.
    pub(crate) async fn follow_moves_unlocked(&self, paths: &[String], auth: Auth<'_>) -> Result<Vec<String>, SvnError> {
        let mut followed = Vec::new();
        for p in paths {
            if !self.is_tree_conflicted(p).await? {
                continue;
            }
            // No --accept: svn's resolver. --depth empty: only this path.
            // It exits 0 whether or not it found a move; status tells.
            self.svn
                .run_with(["resolve", "--depth", "empty", "--", &peg_safe(p)], RunOptions { cwd: Some(&self.root), auth })
                .await?;
            if !self.is_tree_conflicted(p).await? {
                followed.push(p.clone());
            }
        }
        Ok(followed)
    }

    async fn path_status(&self, path: &str) -> Result<Option<crate::model::FileStatus>, SvnError> {
        let out = self.run(&["status", "--xml", "--depth", "empty", "--", &peg_safe(path)]).await?;
        Ok(crate::parse::status::parse_status(&out.stdout)?.into_iter().next())
    }

    async fn is_tree_conflicted(&self, path: &str) -> Result<bool, SvnError> {
        Ok(self.path_status(path).await?.is_some_and(|s| s.tree_conflicted))
    }

    async fn has_conflict_unlocked(&self, path: &str) -> Result<bool, SvnError> {
        Ok(self.path_status(path).await?.is_some_and(|s| {
            s.tree_conflicted || s.item == ItemStatus::Conflicted || s.props == crate::model::PropStatus::Conflicted
        }))
    }

    async fn tree_conflict_unlocked(&self, path: &str) -> Result<Conflict, SvnError> {
        let out = self.run(&["info", "--xml", "--", &peg_safe(path)]).await?;
        parse_conflicts(&out.stdout)?
            .into_iter()
            .find(|c| c.kind == ConflictKind::Tree)
            .ok_or(SvnError::InvalidPath { path: path.to_owned(), reason: "has no tree conflict" })
    }
}

/// Whether `content` has a line starting with `<<<<<<< ` and a later line
/// starting with `>>>>>>> `. Works on bytes, so any encoding or line ending.
pub fn has_conflict_markers(content: &[u8]) -> bool {
    let mut open = false;
    for line in content.split(|&b| b == b'\n') {
        if line.starts_with(b"<<<<<<< ") || line == b"<<<<<<<" || line == b"<<<<<<<\r" {
            open = true;
        } else if open && (line.starts_with(b">>>>>>> ") || line.starts_with(b">>>>>>>\r") || line == b">>>>>>>") {
            return true;
        }
    }
    false
}

/// What can be done about a tree conflict, the suggested choice first.
/// `action` is what the update/merge tried, `reason` what had happened
/// locally; `kind` is the local path's kind, `incoming` the incoming one's.
fn tree_choices(operation: &str, action: &str, reason: &str, kind: &str, incoming: &str) -> Vec<ResolveChoice> {
    use ResolveChoice::*;
    match (action, reason) {
        // I moved it away, an edit came in: svn applies it at the new place.
        ("edit", "moved-away") if operation != "merge" => vec![MineConflict, Working],
        // Deleted there. A rename would usually have been followed already
        // (update, switch and merge run svn's resolver), so following comes
        // last, for conflicts left by other tools.
        ("delete", "edit") => vec![Working, AcceptDeletion, FollowMove],
        // Edited there, gone here: unless it follows a rename, the edit is
        // dropped when marked resolved.
        ("edit", "missing") | ("edit", "deleted") | ("edit", "moved-away") => vec![Working, FollowMove],
        // Both sides added a file of that name.
        ("add", "obstruction") | ("add", "add") if kind == "file" && incoming == "file" => vec![Working, TheirsFull],
        _ => vec![Working],
    }
}

/// Parses the conflicts of one entry from `svn info --xml`. For property
/// conflicts, `prop_reject_text` holds the `.prej` path (the caller reads it).
pub(crate) fn parse_conflicts(xml_text: &str) -> Result<Vec<Conflict>, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut out = Vec::new();
    for entry in doc.children_named("entry") {
        for el in &entry.children {
            let is_tree = el.name == "tree-conflict";
            if el.name != "conflict" && !is_tree {
                continue;
            }
            let revision = |side: &str| {
                el.children_named("version")
                    .find(|v| v.attr("side") == Some(side))
                    .and_then(|v| v.attr("revision"))
                    .and_then(|r| r.parse().ok())
            };
            let file = |name: &str| el.child_text(name).map(str::to_owned);
            let kind = if is_tree {
                ConflictKind::Tree
            } else if el.attr("type") == Some("property") {
                ConflictKind::Property
            } else {
                ConflictKind::Text
            };
            let mine_file = file("prev-wc-file");
            let binary = kind == ConflictKind::Text && mine_file.is_none();
            let side_url = |side: &str| {
                let v = el.children_named("version").find(|v| v.attr("side") == Some(side))?;
                if v.attr("kind") == Some("none") {
                    return None;
                }
                Some(format!("{}@{}", repo_url(v.attr("repos-url")?, v.attr("path-in-repos")?), v.attr("revision")?))
            };
            let incoming_kind = el.children_named("version").find(|v| v.attr("side") == Some("source-right")).and_then(|v| v.attr("kind"));
            let choices = match kind {
                ConflictKind::Tree => tree_choices(
                    el.attr("operation").unwrap_or("update"),
                    el.attr("action").unwrap_or(""),
                    el.attr("reason").unwrap_or(""),
                    el.attr("kind").unwrap_or(""),
                    incoming_kind.unwrap_or(""),
                ),
                ConflictKind::Text if binary => vec![ResolveChoice::MineFull, ResolveChoice::TheirsFull],
                ConflictKind::Property => vec![ResolveChoice::Working, ResolveChoice::MineFull, ResolveChoice::TheirsFull],
                ConflictKind::Text => vec![
                    ResolveChoice::MineConflict,
                    ResolveChoice::TheirsConflict,
                    ResolveChoice::Working,
                    ResolveChoice::MineFull,
                    ResolveChoice::TheirsFull,
                ],
            };
            out.push(Conflict {
                kind,
                operation: el.attr("operation").unwrap_or("update").to_owned(),
                left_revision: revision("source-left"),
                right_revision: revision("source-right"),
                binary,
                base_file: file("prev-base-file"),
                mine_file,
                theirs_file: file("cur-base-file"),
                prop_reject_text: file("prop-file"),
                tree_action: is_tree.then(|| el.attr("action").map(str::to_owned)).flatten(),
                tree_reason: is_tree.then(|| el.attr("reason").map(str::to_owned)).flatten(),
                victim_kind: is_tree.then(|| el.attr("kind").map(str::to_owned)).flatten(),
                left_url: if is_tree { side_url("source-left") } else { None },
                incoming_url: if is_tree { side_url("source-right") } else { None },
                choices,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<info>
<entry kind="file" path="t.txt" revision="2">
<conflict operation="update" type="text">
<version revision="1" side="source-left" kind="file" path-in-repos="t.txt"/>
<version side="source-right" kind="file" path-in-repos="t.txt" revision="2"/>
<prev-base-file>/w/t.txt.r1</prev-base-file>
<prev-wc-file>/w/t.txt.mine</prev-wc-file>
<cur-base-file>/w/t.txt.r2</cur-base-file>
</conflict>
<conflict operation="update" type="property">
<version side="source-left" kind="file" revision="1"/>
<version side="source-right" kind="file" revision="2"/>
<prop-file>/w/t.txt.prej</prop-file>
</conflict>
<tree-conflict action="delete" operation="merge" kind="file" reason="edit" victim="t.txt">
<version revision="3" side="source-left" kind="file"/>
<version side="source-right" kind="none" revision="7"/>
</tree-conflict>
</entry>
</info>"#;

    #[test]
    fn parses_each_kind_of_conflict() {
        let c = parse_conflicts(XML).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].kind, ConflictKind::Text);
        assert_eq!((c[0].left_revision, c[0].right_revision), (Some(1), Some(2)));
        assert_eq!(c[0].mine_file.as_deref(), Some("/w/t.txt.mine"));
        assert_eq!(c[0].theirs_file.as_deref(), Some("/w/t.txt.r2"));
        assert!(!c[0].binary);
        assert_eq!(c[0].choices[0], ResolveChoice::MineConflict);

        assert_eq!(c[1].kind, ConflictKind::Property);
        assert_eq!(c[1].prop_reject_text.as_deref(), Some("/w/t.txt.prej"));

        assert_eq!(c[2].kind, ConflictKind::Tree);
        assert_eq!(c[2].operation, "merge");
        assert_eq!((c[2].tree_action.as_deref(), c[2].tree_reason.as_deref()), (Some("delete"), Some("edit")));
        assert_eq!(c[2].choices, [ResolveChoice::Working, ResolveChoice::AcceptDeletion, ResolveChoice::FollowMove]);
        assert_eq!(c[2].victim_kind.as_deref(), Some("file"));
        assert_eq!(c[2].left_url, None, "the test XML has no repos-url");
        assert_eq!(c[2].incoming_url, None, "an incoming deletion has no right side");
    }

    #[test]
    fn binary_text_conflict_has_no_mine_file_and_only_full_choices() {
        let xml = r#"<info><entry path="b.bin"><conflict operation="update" type="text">
<prev-base-file>/w/b.bin.r1</prev-base-file><cur-base-file>/w/b.bin.r2</cur-base-file>
</conflict></entry></info>"#;
        let c = parse_conflicts(xml).unwrap();
        assert!(c[0].binary);
        assert_eq!(c[0].choices, [ResolveChoice::MineFull, ResolveChoice::TheirsFull]);
    }

    #[test]
    fn detects_conflict_markers_in_any_encoding() {
        assert!(has_conflict_markers(b"a\n<<<<<<< .mine\nx\n=======\ny\n>>>>>>> .r2\nb\n"));
        assert!(has_conflict_markers(b"<<<<<<< .mine\r\n\xb0\xa1\r\n=======\r\n>>>>>>> .r2\r\n"));
        assert!(!has_conflict_markers(b"a\nb\n"));
        assert!(!has_conflict_markers(b">>>>>>> before\n<<<<<<< only open\n"));
    }
}
