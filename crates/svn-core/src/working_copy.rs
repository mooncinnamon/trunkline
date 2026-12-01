use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use tokio::sync::Mutex;

use crate::model::{CommitResult, FileDiff, FileStatus, ItemStatus, PropStatus, WorkingCopyInfo};
use crate::parse::{
    diff,
    info::{parse_conflict_files, parse_info},
    status::parse_status,
};
use crate::{Auth, RunOptions, Svn, SvnError, SvnOutput};

/// A checked-out working copy. All operations on one instance run one at a
/// time, so svn never sees concurrent access to the same working copy
/// (which fails with `E155004: working copy locked`).
#[derive(Debug)]
pub struct WorkingCopy {
    pub(crate) svn: Svn,
    pub(crate) root: PathBuf,
    pub(crate) lock: Mutex<()>,
}

impl WorkingCopy {
    /// Opens the working copy containing `path` (which may be a subfolder).
    pub async fn open(svn: Svn, path: &Path) -> Result<(Self, WorkingCopyInfo), SvnError> {
        let out = svn.run_with(["info", "--xml", "."], RunOptions { cwd: Some(path), ..Default::default() }).await?;
        let mut info = parse_info(&out.stdout)?;
        let root = PathBuf::from(&info.root);
        if root != path {
            // Opened from a subfolder: report the root's own URL and revision.
            let out = svn.run_with(["info", "--xml", "."], RunOptions { cwd: Some(&root), ..Default::default() }).await?;
            info = parse_info(&out.stdout)?;
        }
        Ok((Self { svn, root, lock: Mutex::new(()) }, info))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn svn(&self) -> &Svn {
        &self.svn
    }

    /// Whether an operation is running on this working copy right now (e.g.
    /// so a file watcher can hold its events until it finishes).
    pub fn is_busy(&self) -> bool {
        self.lock.try_lock().is_err()
    }

    pub async fn info(&self) -> Result<WorkingCopyInfo, SvnError> {
        let _guard = self.lock.lock().await;
        let out = self.run(&["info", "--xml", "."]).await?;
        parse_info(&out.stdout)
    }

    /// Changed, unversioned, missing and conflicted paths.
    pub async fn status(&self) -> Result<Vec<FileStatus>, SvnError> {
        let _guard = self.lock.lock().await;
        self.status_unlocked().await
    }

    /// Diff of one path against its base revision. Unversioned files are
    /// shown as entirely added.
    pub async fn diff(&self, rel: &str) -> Result<FileDiff, SvnError> {
        let abs = self.resolve_or_root(rel)?;
        let _guard = self.lock.lock().await;

        let target = peg_safe(rel);
        let out = self.run(&["status", "--xml", "--depth", "empty", "--", &target]).await?;
        let item = parse_status(&out.stdout)?.first().map(|s| s.item);

        if item == Some(ItemStatus::Unversioned) {
            if abs.is_dir() {
                return Ok(FileDiff { path: rel.to_owned(), ..Default::default() });
            }
            let content = read_prefix(&abs, diff::MAX_DIFF_BYTES + 1).await?;
            return Ok(diff::new_file_diff(rel, &content));
        }

        // Unlike the other subcommands, `svn diff` rejects the trailing `@`
        // and reads an `@` inside a working-copy file name literally.
        // --depth empty: for a folder (e.g. the root after a merge), only its
        // own property changes, not everything below it.
        let out = self.run(&["diff", "--internal-diff", "--depth", "empty", "--", rel]).await?;
        Ok(diff::parse_unified(rel, &out.stdout))
    }

    /// Commits exactly the given paths. Unversioned paths are added and
    /// missing paths deleted first; parent folders that are newly added are
    /// included automatically because svn requires them.
    pub async fn commit(&self, paths: &[String], message: &str, auth: Auth<'_>) -> Result<CommitResult, SvnError> {
        for p in paths {
            self.resolve_or_root(p)?;
        }
        let _guard = self.lock.lock().await;

        let before: HashMap<String, FileStatus> =
            self.status_unlocked().await?.into_iter().map(|s| (s.path.clone(), s)).collect();

        // Both sides of a move must be committed together (svn E200009).
        let paths = &with_move_partners(paths, &before);
        let mut to_add = Vec::new();
        let mut to_delete = Vec::new();
        for p in paths {
            let status = before
                .get(p)
                .ok_or(SvnError::NotCommittable { path: p.clone(), reason: "no local changes" })?;
            if !status.is_committable() {
                return Err(SvnError::NotCommittable { path: p.clone(), reason: "resolve the conflict first" });
            }
            match status.item {
                ItemStatus::Unversioned => to_add.push(p.as_str()),
                ItemStatus::Missing => to_delete.push(p.as_str()),
                _ => {}
            }
        }

        if !to_add.is_empty() {
            self.run_targets(&["add", "--parents", "--depth", "infinity"], &to_add).await?;
        }
        let result = self.commit_scheduled(paths, &to_add, &to_delete, message, auth).await;
        if result.is_err() && !to_add.is_empty() {
            // Undo our `svn add` so a failed commit leaves files as the user had
            // them. (Reverting an add keeps the file on disk.)
            let _ = self.run_targets(&["revert", "--depth", "infinity"], &to_add).await;
        }
        result
    }

    async fn commit_scheduled(
        &self,
        paths: &[String],
        added_now: &[&str],
        to_delete: &[&str],
        message: &str,
        auth: Auth<'_>,
    ) -> Result<CommitResult, SvnError> {
        if !to_delete.is_empty() {
            self.run_targets(&["delete"], to_delete).await?;
        }

        let after: HashMap<String, FileStatus> =
            self.status_unlocked().await?.into_iter().map(|s| (s.path.clone(), s)).collect();
        let targets = commit_targets(paths, added_now, &after);

        let mut msg_file = tempfile::NamedTempFile::new()?;
        msg_file.write_all(message.as_bytes())?;
        msg_file.flush()?;
        let msg_path = msg_file.path().to_string_lossy().into_owned();

        let target_refs: Vec<&str> = targets.iter().map(String::as_str).collect();
        let out = self
            .run_targets_with(&["commit", "--depth", "empty", "--encoding", "UTF-8", "-F", &msg_path], &target_refs, auth)
            .await?;
        Ok(CommitResult { revision: parse_committed_revision(&out.stdout) })
    }

    /// Status without the conflict files svn leaves next to conflicted paths
    /// (`a.txt.mine`, `a.txt.r3`, …). They are svn's scratch copies, removed
    /// once the conflict is resolved, and must never be committed.
    pub(crate) async fn status_unlocked(&self) -> Result<Vec<FileStatus>, SvnError> {
        let out = self.run(&["status", "--xml", "."]).await?;
        let mut list = parse_status(&out.stdout)?;
        for s in &mut list {
            s.is_dir = self.root.join(&s.path).is_dir();
        }

        let conflicted: Vec<&str> = list
            .iter()
            .filter(|s| s.item == ItemStatus::Conflicted || s.props == PropStatus::Conflicted || s.tree_conflicted)
            .map(|s| s.path.as_str())
            .collect();
        if !conflicted.is_empty() {
            // Best effort: if svn cannot describe a conflict, show its files
            // rather than failing the whole status.
            let artifacts: HashSet<PathBuf> = match self.run_targets(&["info", "--xml"], &conflicted).await {
                Ok(out) => parse_conflict_files(&out.stdout).unwrap_or_default().into_iter().map(PathBuf::from).collect(),
                Err(_) => HashSet::new(),
            };
            list.retain(|s| s.item != ItemStatus::Unversioned || !artifacts.contains(&self.root.join(&s.path)));
        }
        Ok(list)
    }

    pub(crate) async fn run(&self, args: &[&str]) -> Result<SvnOutput, SvnError> {
        self.svn.run_with(args, RunOptions { cwd: Some(&self.root), ..Default::default() }).await
    }

    pub(crate) async fn run_targets(&self, args: &[&str], targets: &[&str]) -> Result<SvnOutput, SvnError> {
        self.run_targets_with(args, targets, Auth::default()).await
    }

    /// Runs `args -- target@…` so paths starting with `-` or containing `@`
    /// are never misread as options or peg revisions.
    pub(crate) async fn run_targets_with(&self, args: &[&str], targets: &[&str], auth: Auth<'_>) -> Result<SvnOutput, SvnError> {
        let pegged: Vec<String> = targets.iter().map(|t| peg_safe(t)).collect();
        let mut all: Vec<&str> = args.to_vec();
        all.push("--");
        all.extend(pegged.iter().map(String::as_str));
        self.svn.run_with(&all, RunOptions { cwd: Some(&self.root), auth }).await
    }

    /// Like [`resolve`](Self::resolve), but also accepts `.` for the root
    /// itself (whose property changes, e.g. merge info, can be committed,
    /// reverted, diffed and conflicted). Never used for operations that
    /// would delete or move the path.
    pub(crate) fn resolve_or_root(&self, rel: &str) -> Result<PathBuf, SvnError> {
        if rel == "." { Ok(self.root.clone()) } else { self.resolve(rel) }
    }

    /// Validates a path relative to the root, refusing anything that could
    /// point outside the working copy.
    pub(crate) fn resolve(&self, rel: &str) -> Result<PathBuf, SvnError> {
        let invalid = |reason| SvnError::InvalidPath { path: rel.to_owned(), reason };
        if rel.is_empty() {
            return Err(invalid("empty path"));
        }
        let path = Path::new(rel);
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(invalid("must be relative to the working copy root, without `..`"));
        }
        Ok(self.root.join(path))
    }
}

/// The paths passed to `svn commit --depth empty`: the selection, everything
/// under folders this commit just added, and newly added ancestors.
fn commit_targets(paths: &[String], added_now: &[&str], status: &HashMap<String, FileStatus>) -> Vec<String> {
    let mut targets: BTreeSet<String> = paths.iter().cloned().collect();

    for dir in added_now {
        let prefix = format!("{dir}/");
        targets.extend(status.keys().filter(|k| k.starts_with(&prefix)).cloned());
    }

    let is_new = |p: &str| status.get(p).is_some_and(|s| matches!(s.item, ItemStatus::Added | ItemStatus::Replaced));
    let ancestors: Vec<String> = targets
        .iter()
        .flat_map(|t| t.match_indices('/').map(move |(i, _)| t[..i].to_owned()))
        .filter(|a| is_new(a))
        .collect();
    targets.extend(ancestors);

    targets.into_iter().collect()
}

/// `paths` plus the other side of every move among them, in order.
pub(crate) fn with_move_partners(paths: &[String], status: &HashMap<String, FileStatus>) -> Vec<String> {
    let mut out: Vec<String> = paths.to_vec();
    for p in paths {
        if let Some(partner) = status.get(p).and_then(FileStatus::move_partner)
            && status.contains_key(partner)
            && !out.iter().any(|o| o == partner)
        {
            out.push(partner.to_owned());
        }
    }
    out
}

/// A trailing `@` stops svn from treating an `@` inside the name as a peg revision.
pub(crate) fn peg_safe(path: &str) -> String {
    format!("{path}@")
}

fn parse_committed_revision(stdout: &str) -> Option<u32> {
    stdout
        .lines()
        .find_map(|l| l.strip_prefix("Committed revision "))
        .and_then(|r| r.trim_end_matches('.').parse().ok())
}

async fn read_prefix(path: &Path, limit: usize) -> Result<Vec<u8>, SvnError> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path).await?;
    let mut buf = Vec::new();
    file.take(limit as u64).read_to_end(&mut buf).await?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(path: &str, item: ItemStatus) -> (String, FileStatus) {
        let s = FileStatus {
            path: path.into(),
            item,
            props: PropStatus::None,
            tree_conflicted: false,
            is_dir: false,
            changelist: None,
            moved_from: None,
            moved_to: None,
        };
        (path.into(), s)
    }

    #[test]
    fn targets_include_new_ancestors_and_children_of_newly_added_dirs() {
        let status: HashMap<_, _> = [
            st("old", ItemStatus::Normal),
            st("newd", ItemStatus::Added),
            st("newd/a.txt", ItemStatus::Added),
            st("newd/sub", ItemStatus::Added),
            st("newd/sub/b.txt", ItemStatus::Added),
            st("pre", ItemStatus::Added),
            st("pre/x.txt", ItemStatus::Added),
            st("pre/y.txt", ItemStatus::Added),
        ]
        .into();
        let paths = vec!["newd".to_string(), "pre/x.txt".to_string(), "old/m.txt".to_string()];
        let targets = commit_targets(&paths, &["newd"], &status);
        // pre/y.txt was added earlier and not selected, so it stays out.
        assert_eq!(targets, ["newd", "newd/a.txt", "newd/sub", "newd/sub/b.txt", "old/m.txt", "pre", "pre/x.txt"]);
    }

    #[test]
    fn parses_commit_output() {
        assert_eq!(parse_committed_revision("Adding a\nTransmitting file data .done\nCommitting transaction...\nCommitted revision 12.\n"), Some(12));
        assert_eq!(parse_committed_revision(""), None);
    }
}
