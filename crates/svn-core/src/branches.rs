//! Branches and tags in the standard `trunk` / `branches/*` / `tags/*`
//! layout: listing, creating, switching and merging.

use std::io::Write;

use serde::{Deserialize, Serialize};

use crate::log::escape_url_path;
use crate::model::{ItemStatus, UpdateResult};
use crate::parse::update::{notification, parse_update};
use crate::working_copy::peg_safe;
use crate::{Auth, RunOptions, Svn, SvnError, WorkingCopy, xml};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum BranchKind {
    Trunk,
    Branch,
    Tag,
}

/// Where a working copy sits in the standard layout, from its relative URL.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// Project folder holding trunk/branches/tags, relative to the
    /// repository root without slashes (`""` when they sit at the root).
    pub project: String,
    pub kind: BranchKind,
    /// `trunk`, or the branch or tag name.
    pub name: String,
    /// Path below the branch when a subfolder is checked out (`""` normally).
    /// Switching and merging are only offered for whole branches.
    pub subpath: String,
}

impl Layout {
    /// Path of a trunk/branch/tag relative to the repository root.
    pub fn item_path(&self, kind: BranchKind, name: &str) -> String {
        let item = match kind {
            BranchKind::Trunk => "trunk".to_owned(),
            BranchKind::Branch => format!("branches/{name}"),
            BranchKind::Tag => format!("tags/{name}"),
        };
        if self.project.is_empty() { item } else { format!("{}/{item}", self.project) }
    }
}

/// Finds the first `trunk`, `branches/<name>` or `tags/<name>` in a
/// relative URL such as `^/proj/branches/%ED%95%9C/src`.
pub fn detect_layout(relative_url: &str) -> Option<Layout> {
    let path = relative_url.strip_prefix('^')?.trim_matches('/');
    let segs: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(percent_decode).collect();
    for (i, seg) in segs.iter().enumerate() {
        let (kind, name, end) = match seg.as_str() {
            "trunk" => (BranchKind::Trunk, "trunk".to_owned(), i + 1),
            "branches" if i + 1 < segs.len() => (BranchKind::Branch, segs[i + 1].clone(), i + 2),
            "tags" if i + 1 < segs.len() => (BranchKind::Tag, segs[i + 1].clone(), i + 2),
            _ => continue,
        };
        return Some(Layout { project: segs[..i].join("/"), kind, name, subpath: segs[end..].join("/") });
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok())
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        if let Some(b) = hex {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Full URL of `path` (relative to the repository root, unescaped).
pub fn repo_url(repository_root: &str, path: &str) -> String {
    format!("{}/{}", repository_root.trim_end_matches('/'), escape_url_path(path))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BranchItem {
    pub kind: BranchKind,
    pub name: String,
    pub url: String,
    /// Last revision that changed it.
    pub revision: Option<u32>,
    pub author: Option<String>,
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BranchList {
    /// `None` when the working copy is not inside trunk, a branch or a tag.
    pub layout: Option<Layout>,
    /// Trunk first, then branches, then tags, each sorted by name.
    pub items: Vec<BranchItem>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    /// The working copy was updated first; the revision it is now at.
    pub updated_to: Option<u32>,
    /// False when the preliminary update left conflicts and the merge was not run.
    pub merged: bool,
    pub changed: u32,
    pub conflicts: Vec<String>,
    /// svn stopped after part of the revisions because of conflicts; merge
    /// again after resolving them to bring in the rest.
    pub interrupted: bool,
    /// The revisions svn merged, as it reported them ("r5" or "r5-r9"), in
    /// order. With `interrupted`, the ones after these were not merged.
    pub applied: Vec<String>,
    /// Tree conflicts svn resolved by following a rename on one side. Not
    /// in `conflicts`.
    pub moves_followed: Vec<String>,
}

/// Checks a new branch or tag name.
pub fn validate_branch_name(name: &str) -> Result<(), SvnError> {
    let invalid = |reason| SvnError::InvalidPath { path: name.to_owned(), reason };
    if name.trim() != name || name.is_empty() {
        return Err(invalid("must not be empty or start/end with spaces"));
    }
    if name == "." || name == ".." || name.starts_with('-') {
        return Err(invalid("is not a usable name"));
    }
    if name.chars().any(|c| matches!(c, '/' | '\\' | '@' | '%' | '#' | '?') || c.is_control()) {
        return Err(invalid("must not contain / \\ @ % # ? or control characters"));
    }
    Ok(())
}

impl Svn {
    /// Trunk, branches and tags of the project the working copy belongs to.
    pub async fn list_branches(
        &self,
        repository_root: &str,
        relative_url: &str,
        auth: Auth<'_>,
    ) -> Result<BranchList, SvnError> {
        let Some(layout) = detect_layout(relative_url) else {
            return Ok(BranchList { layout: None, items: Vec::new() });
        };
        let project_url = repo_url(repository_root, &layout.project);
        let opts = || RunOptions { cwd: None, auth };

        let top = self.run_with(["ls", "--xml", "--", &peg_safe(&project_url)], opts()).await?;
        let top = parse_ls(&top.stdout)?;
        let mut items = Vec::new();
        let mut containers = Vec::new();
        for (_, entries) in &top {
            for e in entries {
                match e.name.as_str() {
                    "trunk" => items.push(e.to_item(BranchKind::Trunk, &project_url)),
                    "branches" | "tags" => containers.push(e.name.clone()),
                    _ => {}
                }
            }
        }

        if !containers.is_empty() {
            let mut args = vec!["ls".to_owned(), "--xml".to_owned(), "--".to_owned()];
            args.extend(containers.iter().map(|c| peg_safe(&format!("{project_url}/{c}"))));
            let out = self.run_with(&args, opts()).await?;
            for (path, entries) in parse_ls(&out.stdout)? {
                let (kind, container) =
                    if path.ends_with("/tags") { (BranchKind::Tag, "tags") } else { (BranchKind::Branch, "branches") };
                let base = format!("{project_url}/{container}");
                let mut list: Vec<BranchItem> = entries.iter().map(|e| e.to_item(kind, &base)).collect();
                list.sort_by(|a, b| a.name.cmp(&b.name));
                items.extend(list);
            }
        }
        Ok(BranchList { layout: Some(layout), items })
    }

    /// Creates a branch or tag by copying `source_url` (at `revision`, or
    /// the latest) on the server. Returns the new revision. Fails with
    /// `AlreadyExists` instead of copying *into* an existing folder.
    pub async fn create_copy(
        &self,
        source_url: &str,
        revision: Option<u32>,
        dest_url: &str,
        message: &str,
        auth: Auth<'_>,
    ) -> Result<Option<u32>, SvnError> {
        match self.run_with(["info", "--xml", "--", &peg_safe(dest_url)], RunOptions { cwd: None, auth }).await {
            Ok(_) => return Err(SvnError::AlreadyExists { url: dest_url.to_owned() }),
            Err(SvnError::CommandFailed { stderr, .. }) if stderr.contains("W170000") => {}
            Err(e) => return Err(e),
        }

        let mut msg = tempfile::NamedTempFile::new()?;
        msg.write_all(message.as_bytes())?;
        msg.flush()?;
        let msg_path = msg.path().to_string_lossy().into_owned();
        let source = match revision {
            Some(r) => format!("{source_url}@{r}"),
            None => peg_safe(source_url),
        };
        let out = self
            .run_with(
                ["copy", "--encoding", "UTF-8", "-F", &msg_path, "--", &source, dest_url],
                RunOptions { cwd: None, auth },
            )
            .await?;
        Ok(committed_revision(&out.stdout))
    }

    /// Deletes `url` (a branch or tag) on the server in one commit. It stays
    /// in the history: copying it from the revision before the deletion
    /// brings it back. Returns the new revision.
    pub async fn delete_url(&self, url: &str, message: &str, auth: Auth<'_>) -> Result<Option<u32>, SvnError> {
        let mut msg = tempfile::NamedTempFile::new()?;
        msg.write_all(message.as_bytes())?;
        msg.flush()?;
        let msg_path = msg.path().to_string_lossy().into_owned();
        let out = self
            .run_with(["delete", "--encoding", "UTF-8", "-F", &msg_path, "--", &peg_safe(url)], RunOptions { cwd: None, auth })
            .await?;
        Ok(committed_revision(&out.stdout))
    }
}

/// The revision in svn's "Committed revision N." line.
fn committed_revision(stdout: &str) -> Option<u32> {
    stdout.lines().find_map(|l| l.strip_prefix("Committed revision ")).and_then(|r| r.trim_end_matches('.').parse().ok())
}

impl WorkingCopy {
    /// Switches the whole working copy to `url` (another branch, tag or
    /// trunk). Local changes are carried over; conflicts are left to resolve.
    pub async fn switch(&self, url: &str, auth: Auth<'_>, on_path: &mut (dyn FnMut(&str) + Send)) -> Result<UpdateResult, SvnError> {
        let _guard = self.lock.lock().await;
        let target = peg_safe(url);
        let out = self
            .svn
            .run_with_progress(["switch", "--accept", "postpone", "--", &target, "."], RunOptions { cwd: Some(&self.root), auth }, &mut |line| {
                if let Some((_, p)) = notification(line) {
                    on_path(p);
                }
            })
            .await?;
        let mut result = parse_update(&out.stdout);
        self.follow_moves_in(&mut result.conflicts, &mut result.moves_followed, auth).await?;
        Ok(result)
    }

    /// Revisions of `source_url` not yet merged into the working copy.
    pub async fn eligible_revisions(&self, source_url: &str, auth: Auth<'_>) -> Result<Vec<u32>, SvnError> {
        let _guard = self.lock.lock().await;
        let out = self
            .svn
            .run_with(
                ["mergeinfo", "--show-revs", "eligible", "--", &peg_safe(source_url), "."],
                RunOptions { cwd: Some(&self.root), auth },
            )
            .await?;
        Ok(out.stdout.lines().filter_map(|l| l.trim().strip_prefix('r')?.parse().ok()).collect())
    }

    /// Merges from `source_url` into the working copy. `revisions: None`
    /// is svn's automatic merge of everything not merged yet (which also
    /// handles merging a branch back); `Some` merges only those revisions
    /// (cherry-pick, `-c`). Requires a working copy without local changes,
    /// and updates it first because svn refuses to merge into a
    /// mixed-revision working copy (as left by a commit).
    pub async fn merge(
        &self,
        source_url: &str,
        revisions: Option<&[u32]>,
        auth: Auth<'_>,
        on_path: &mut (dyn FnMut(&str) + Send),
    ) -> Result<MergeResult, SvnError> {
        let change = match revisions {
            None => None,
            Some([]) => return Err(SvnError::InvalidPath { path: source_url.to_owned(), reason: "no revisions chosen" }),
            Some(revs) => {
                let mut revs = revs.to_vec();
                revs.sort_unstable();
                revs.dedup();
                Some(revs.iter().map(u32::to_string).collect::<Vec<_>>().join(","))
            }
        };
        let source = peg_safe(source_url);
        let mut args = vec!["merge", "--accept", "postpone"];
        if let Some(c) = &change {
            args.extend(["-c", c]);
        }
        args.extend(["--", &source, "."]);
        self.merge_with(&args, auth, on_path).await
    }

    /// Undoes what `revision` changed, in the working copy (a reverse merge,
    /// `svn merge -c -N`). The result still has to be committed. Undoing a
    /// merge commit also removes its merge info, so a later merge brings
    /// those changes in again.
    pub async fn revert_revision(
        &self,
        revision: u32,
        auth: Auth<'_>,
        on_path: &mut (dyn FnMut(&str) + Send),
    ) -> Result<MergeResult, SvnError> {
        let info = self.info().await?;
        // Pegged at the working copy's revision, not at `revision`: svn then
        // follows the path's history back through the copy that made a
        // branch, so revisions from before the branch work too.
        let source = format!("{}@{}", info.url, info.revision);
        let change = format!("-{revision}");
        self.merge_with(&["merge", "--accept", "postpone", "-c", &change, "--", &source, "."], auth, on_path).await
    }

    async fn merge_with(&self, args: &[&str], auth: Auth<'_>, on_path: &mut (dyn FnMut(&str) + Send)) -> Result<MergeResult, SvnError> {
        let _guard = self.lock.lock().await;
        let changed = self
            .status_unlocked()
            .await?
            .into_iter()
            .filter(|s| !matches!(s.item, ItemStatus::Unversioned | ItemStatus::External | ItemStatus::Ignored))
            .count();
        if changed > 0 {
            return Err(SvnError::LocalChanges { count: changed as u32 });
        }

        let opts = || RunOptions { cwd: Some(&self.root), auth };
        let up = self.svn.run_with(["update", "--accept", "postpone", "."], opts()).await?;
        let up = parse_update(&up.stdout);
        let mut result = MergeResult { updated_to: up.revision, ..Default::default() };
        if !up.conflicts.is_empty() {
            result.conflicts = up.conflicts;
            return Ok(result);
        }

        let mut lines = Vec::new();
        let run = self
            .svn
            .run_with_progress(args, opts(), &mut |line| {
                if let Some((_, p)) = notification(line) {
                    on_path(p);
                }
                lines.push(line.to_owned());
            })
            .await;
        match run {
            Ok(_) => {}
            // E155015: svn merged some revisions, hit conflicts and stopped.
            Err(e) if e.has_code("E155015") => result.interrupted = true,
            Err(e) => return Err(e),
        }
        let all = parse_update(&lines.join("\n"));
        result.merged = true;
        result.changed = parse_update(&content_lines(&lines).join("\n")).changed;
        result.conflicts = all.conflicts;
        result.applied = applied_ranges(&lines);
        self.follow_moves_in(&mut result.conflicts, &mut result.moves_followed, auth).await?;
        Ok(result)
    }

    /// The revisions a merge from `source_url` would bring in, newest first,
    /// with their log. `sync` marks revisions that only merged other
    /// branches into the source (merge info on its root): picked one by
    /// one they would re-apply those other changes.
    pub async fn merge_candidates(&self, source_url: &str, auth: Auth<'_>) -> Result<Vec<MergeCandidate>, SvnError> {
        let revs = self.eligible_revisions(source_url, auth).await?;
        let (Some(&min), Some(&max)) = (revs.iter().min(), revs.iter().max()) else { return Ok(Vec::new()) };
        let info = self.info().await?;
        let range = format!("{max}:{min}");
        let out = self
            .svn
            .run_with(["log", "--xml", "--verbose", "-r", &range, "--", &peg_safe(source_url)], RunOptions { cwd: None, auth })
            .await?;
        let root_path = percent_decode(source_url.strip_prefix(info.repository_root.as_str()).unwrap_or(""));
        let wanted: std::collections::HashSet<u32> = revs.into_iter().collect();
        Ok(crate::log::parse_log(&out.stdout)?
            .into_iter()
            .filter(|e| wanted.contains(&e.revision))
            .map(|entry| {
                let sync = entry.changed_paths.iter().any(|p| p.path == root_path && p.prop_mods);
                MergeCandidate { entry, sync }
            })
            .collect())
    }
}

/// A revision `merge_candidates` found.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MergeCandidate {
    pub entry: crate::LogEntry,
    /// Only records a merge into the source (e.g. "sync trunk into dev").
    pub sync: bool,
}

/// The lines of merge output that describe content changes: those under
/// `--- Merging …` / `--- Reverse-merging …` headers, not under
/// `--- Recording mergeinfo …` or `--- Eliding mergeinfo …` (which only
/// touch merge info). A `-c 5,7` merge has several such sections.
/// The revision ranges in `--- Merging r5 into '.':` and
/// `--- Merging r5 through r9 into …` headers, without repeats.
fn applied_ranges(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in lines {
        let Some(rest) = l.strip_prefix("--- Merging r").or_else(|| l.strip_prefix("--- Reverse-merging r")) else { continue };
        let words: Vec<&str> = rest.split(' ').collect();
        let range = match words.as_slice() {
            [a, "through", b, ..] => format!("r{a}-{b}"),
            [a, ..] => format!("r{a}"),
            [] => continue,
        };
        if !out.contains(&range) {
            out.push(range);
        }
    }
    out
}

fn content_lines(lines: &[String]) -> Vec<String> {
    let mut on = false;
    let mut out = Vec::new();
    for l in lines {
        if l.starts_with("--- Merging") || l.starts_with("--- Reverse-merging") {
            on = true;
        } else if l.starts_with("--- ") {
            on = false;
        } else if on {
            out.push(l.clone());
        }
    }
    out
}

struct LsEntry {
    name: String,
    revision: Option<u32>,
    author: Option<String>,
    date: Option<String>,
}

impl LsEntry {
    fn to_item(&self, kind: BranchKind, parent_url: &str) -> BranchItem {
        BranchItem {
            kind,
            name: self.name.clone(),
            url: format!("{parent_url}/{}", escape_url_path(&self.name)),
            revision: self.revision,
            author: self.author.clone(),
            date: self.date.clone(),
        }
    }
}

/// Folders per listed URL from `svn ls --xml` (one or more targets).
fn parse_ls(xml_text: &str) -> Result<Vec<(String, Vec<LsEntry>)>, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut out = Vec::new();
    for list in doc.children_named("list") {
        let path = list.attr("path").unwrap_or_default().trim_end_matches('@').to_owned();
        let entries = list
            .children_named("entry")
            .filter(|e| e.attr("kind") == Some("dir"))
            .filter_map(|e| {
                let commit = e.child("commit");
                Some(LsEntry {
                    name: e.child_text("name")?.to_owned(),
                    revision: commit.and_then(|c| c.attr("revision")).and_then(|r| r.parse().ok()),
                    author: commit.and_then(|c| c.child_text("author")).map(str::to_owned),
                    date: commit.and_then(|c| c.child_text("date")).map(str::to_owned),
                })
            })
            .collect();
        out.push((path, entries));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(rel: &str) -> Option<(String, BranchKind, String, String)> {
        detect_layout(rel).map(|l| (l.project, l.kind, l.name, l.subpath))
    }

    #[test]
    fn reads_merged_ranges_from_headers() {
        let lines: Vec<String> = [
            "--- Merging r125 into '.':",
            "C    m6-branch.txt",
            "--- Recording mergeinfo for merge of r125 into '.':",
            " U   .",
            "--- Merging r3 through r5 into 'src':",
            "--- Merging r125 into 'docs':",
            "--- Reverse-merging r7 into '.':",
            "--- Eliding mergeinfo from '.':",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(applied_ranges(&lines), ["r125", "r3-r5", "r7"]);
    }

    #[test]
    fn detects_layout_from_relative_url() {
        assert_eq!(layout("^/trunk"), Some(("".into(), BranchKind::Trunk, "trunk".into(), "".into())));
        assert_eq!(layout("^/proj/branches/feat"), Some(("proj".into(), BranchKind::Branch, "feat".into(), "".into())));
        assert_eq!(
            layout("^/a/b/tags/v1.0/src/main"),
            Some(("a/b".into(), BranchKind::Tag, "v1.0".into(), "src/main".into()))
        );
        assert_eq!(
            layout("^/branches/%ED%95%9C%EA%B8%80%20x"),
            Some(("".into(), BranchKind::Branch, "한글 x".into(), "".into()))
        );
        assert_eq!(layout("^/"), None);
        assert_eq!(layout("^/branches"), None, "the container itself is not a branch");
        assert_eq!(layout("^/docs/manual"), None);
    }

    #[test]
    fn builds_item_paths_and_urls() {
        let l = detect_layout("^/proj/trunk").unwrap();
        assert_eq!(l.item_path(BranchKind::Branch, "새 기능"), "proj/branches/새 기능");
        assert_eq!(repo_url("svn://h/r/", "proj/branches/새 기능"), "svn://h/r/proj/branches/새%20기능");
        let root = detect_layout("^/trunk").unwrap();
        assert_eq!(root.item_path(BranchKind::Tag, "v1"), "tags/v1");
    }

    #[test]
    fn validates_branch_names() {
        assert!(validate_branch_name("feature-로그인_2").is_ok());
        for bad in ["", " x", "a/b", "..", "-x", "a@1", "a%b", "a\tb"] {
            assert!(validate_branch_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_ls_with_several_targets() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<lists>
<list path="svn://h/r/branches"><entry kind="dir"><name>feat</name><commit revision="3"><author>kim</author><date>2026-11-30T00:00:00Z</date></commit></entry>
<entry kind="file"><name>README</name><commit revision="1"/></entry></list>
<list path="svn://h/r/tags"></list>
</lists>"#;
        let lists = parse_ls(xml).unwrap();
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].1.len(), 1, "files are not branches");
        assert_eq!(lists[0].1[0].name, "feat");
        assert_eq!(lists[0].1[0].revision, Some(3));
        assert!(lists[1].1.is_empty());
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(percent_decode("a%20b%ED%95%9C"), "a b한");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
