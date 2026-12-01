//! Working-copy operations beyond status and commit: update, checking the
//! server for changes, revert, add, delete, ignore and cleanup.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::model::{FileStatus, ItemStatus, RemoteStatus, UpdateResult};
use crate::parse::status::parse_remote_status;
use crate::parse::update::{notification, parse_update};
use crate::working_copy::{peg_safe, with_move_partners};
use crate::{Auth, RunOptions, SvnError, WorkingCopy};

impl WorkingCopy {
    /// Absolute path of `rel`, validated to stay inside the working copy.
    pub fn path_of(&self, rel: &str) -> Result<PathBuf, SvnError> {
        self.resolve(rel)
    }

    /// Updates the whole working copy to the latest revision. Conflicts are
    /// left for the user to resolve (never resolved automatically).
    /// `on_path` is called with each path svn reports as it goes.
    pub async fn update(&self, auth: Auth<'_>, on_path: &mut (dyn FnMut(&str) + Send)) -> Result<UpdateResult, SvnError> {
        let _guard = self.lock.lock().await;
        let out = self
            .svn
            .run_with_progress(
                ["update", "--accept", "postpone", "."],
                RunOptions { cwd: Some(&self.root), auth },
                &mut |line| {
                    if let Some((_, path)) = notification(line) {
                        on_path(path);
                    }
                },
            )
            .await?;
        let mut result = parse_update(&out.stdout);
        self.follow_moves_in(&mut result.conflicts, &mut result.moves_followed, auth).await?;
        Ok(result)
    }

    /// Lets svn resolve the tree conflicts among `conflicts` that come from
    /// a rename (see `follow_moves_unlocked`), moving them to `followed`.
    /// `update --accept postpone` leaves those for us; svn would resolve
    /// them itself if it could ask.
    pub(crate) async fn follow_moves_in(&self, conflicts: &mut Vec<String>, followed: &mut Vec<String>, auth: Auth<'_>) -> Result<(), SvnError> {
        if conflicts.is_empty() {
            return Ok(());
        }
        let done = self.follow_moves_unlocked(conflicts, auth).await?;
        conflicts.retain(|c| !done.contains(c));
        followed.extend(done);
        Ok(())
    }

    /// What the server has changed since this working copy's base, without
    /// changing anything locally (`svn status --show-updates`).
    pub async fn check_remote(&self, auth: Auth<'_>) -> Result<RemoteStatus, SvnError> {
        let _guard = self.lock.lock().await;
        let out = self
            .svn
            .run_with(["status", "--show-updates", "--xml", "."], RunOptions { cwd: Some(&self.root), auth })
            .await?;
        parse_remote_status(&out.stdout, |p| self.root.join(p).is_dir())
    }

    /// Discards local changes to `paths`. Paths that were added, deleted or
    /// replaced are reverted with everything under them (svn requires it);
    /// other paths only on their own, so a folder with a property change
    /// does not take its children's changes with it. Unversioned paths and
    /// paths without changes are skipped.
    pub async fn revert(&self, paths: &[String]) -> Result<(), SvnError> {
        paths.iter().try_for_each(|p| self.resolve_or_root(p).map(drop))?;
        let _guard = self.lock.lock().await;
        let status = self.status_map().await?;
        // Reverting one side of a move alone would leave the other half.
        let paths = &with_move_partners(paths, &status);

        let (mut deep, mut shallow) = (Vec::new(), Vec::new());
        for p in paths {
            let Some(s) = status.get(p) else { continue };
            match s.item {
                ItemStatus::Unversioned => {}
                // Whole subtree: a deleted or moved-away folder is gone from
                // disk (so `is_dir` cannot tell), and for a file infinity is
                // the same as empty.
                ItemStatus::Added | ItemStatus::Deleted | ItemStatus::Replaced => deep.push(p.as_str()),
                _ => shallow.push(p.as_str()),
            }
        }
        if !deep.is_empty() {
            self.run_targets(&["revert", "--depth", "infinity"], &deep).await?;
        }
        if !shallow.is_empty() {
            self.run_targets(&["revert", "--depth", "empty"], &shallow).await?;
        }
        Ok(())
    }

    /// Puts unversioned `paths` (folders with their contents) under version
    /// control. Paths that are already versioned are skipped.
    pub async fn add(&self, paths: &[String]) -> Result<(), SvnError> {
        self.validate(paths)?;
        let _guard = self.lock.lock().await;
        let status = self.status_map().await?;
        let targets: Vec<&str> = paths
            .iter()
            .filter(|p| status.get(*p).is_some_and(|s| s.item == ItemStatus::Unversioned))
            .map(String::as_str)
            .collect();
        if !targets.is_empty() {
            self.run_targets(&["add", "--parents", "--depth", "infinity"], &targets).await?;
        }
        Ok(())
    }

    /// Schedules versioned `paths` for deletion, removing them from disk
    /// (`svn delete --force`, so local changes are discarded). The app moves
    /// files to the Trash first, so their content stays recoverable.
    pub async fn delete(&self, paths: &[String]) -> Result<(), SvnError> {
        self.validate(paths)?;
        if paths.is_empty() {
            return Ok(());
        }
        let _guard = self.lock.lock().await;
        let targets: Vec<&str> = paths.iter().map(String::as_str).collect();
        self.run_targets(&["delete", "--force"], &targets).await?;
        Ok(())
    }

    /// Adds `path` (or, with `by_extension`, `*.<its extension>`) to its
    /// folder's `svn:ignore`. Returns the folder that now has a property
    /// change to commit (`""` for the root).
    pub async fn ignore(&self, path: &str, by_extension: bool) -> Result<String, SvnError> {
        self.resolve(path)?;
        let invalid = |reason| SvnError::InvalidPath { path: path.to_owned(), reason };
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        if name.contains(['\n', '\r']) {
            return Err(invalid("names with line breaks cannot be ignored"));
        }
        let pattern = if by_extension {
            match Path::new(name).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty()) {
                Some(ext) => format!("*.{}", escape_glob(ext)),
                None => return Err(invalid("has no extension")),
            }
        } else {
            escape_glob(name)
        };

        let target = if dir.is_empty() { ".".to_owned() } else { peg_safe(dir) };
        let _guard = self.lock.lock().await;

        let current = match self.run(&["propget", "svn:ignore", "--", &target]).await {
            Ok(out) => out.stdout,
            // W200017: the folder has no svn:ignore yet.
            Err(SvnError::CommandFailed { stderr, .. }) if stderr.contains("W200017") => String::new(),
            Err(e) => return Err(e),
        };
        let mut lines: Vec<&str> = current.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
        if !lines.contains(&pattern.as_str()) {
            lines.push(&pattern);
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(format!("{}\n", lines.join("\n")).as_bytes())?;
            file.flush()?;
            let file_path = file.path().to_string_lossy().into_owned();
            self.run(&["propset", "svn:ignore", "-F", &file_path, "--", &target]).await?;
        }
        Ok(dir.to_owned())
    }

    /// Finishes interrupted operations and releases stale working-copy locks
    /// (`E155004`).
    pub async fn cleanup(&self) -> Result<(), SvnError> {
        let _guard = self.lock.lock().await;
        self.run(&["cleanup", "."]).await?;
        Ok(())
    }

    /// Moves versioned files in `paths` into changelist `name`, or out of
    /// any changelist when `name` is `None`. Folders and unversioned paths
    /// are skipped (svn only puts files in changelists). Returns how many
    /// paths were changed.
    pub async fn set_changelist(&self, paths: &[String], name: Option<&str>) -> Result<usize, SvnError> {
        self.validate(paths)?;
        if let Some(name) = name {
            validate_changelist_name(name)?;
        }
        let _guard = self.lock.lock().await;
        let status = self.status_map().await?;
        let targets: Vec<&str> = paths
            .iter()
            .filter(|p| match status.get(*p) {
                Some(s) => s.item != ItemStatus::Unversioned && !s.is_dir && !self.root.join(p).is_dir(),
                None => self.root.join(p).is_file(),
            })
            .map(String::as_str)
            .collect();
        if targets.is_empty() {
            return Ok(0);
        }
        match name {
            Some(name) => self.run_targets(&["changelist", name], &targets).await?,
            None => self.run_targets(&["changelist", "--remove"], &targets).await?,
        };
        Ok(targets.len())
    }

    /// Renames or moves `from` to `to` (both relative to the root), keeping
    /// its history (`svn move`). Missing parent folders of `to` are added.
    /// An existing `to` is refused: svn would move `from` *into* it. A rename
    /// that only changes letter case goes through a temporary name, as the
    /// macOS file system treats both names as the same file.
    /// Unversioned paths are simply renamed on disk.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SvnError> {
        let src = self.resolve(from)?;
        let dst = self.resolve(to)?;
        if from == to {
            return Ok(());
        }
        let case_only = from.to_lowercase() == to.to_lowercase();
        if !case_only && std::fs::symlink_metadata(&dst).is_ok() {
            return Err(SvnError::AlreadyExists { url: to.to_owned() });
        }
        let _guard = self.lock.lock().await;
        let status = self.status_map().await?;
        let item = status.get(from).map(|s| s.item);
        if item == Some(ItemStatus::Missing) || std::fs::symlink_metadata(&src).is_err() {
            return Err(SvnError::InvalidPath { path: from.to_owned(), reason: "does not exist on disk" });
        }
        if item == Some(ItemStatus::Unversioned) {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&src, &dst)?;
            return Ok(());
        }
        if case_only {
            let tmp = format!("{to}.trunkline-rename");
            self.svn_move(from, &tmp).await?;
            if let Err(e) = self.svn_move(&tmp, to).await {
                let _ = self.svn_move(&tmp, from).await;
                return Err(e);
            }
            return Ok(());
        }
        self.svn_move(from, to).await
    }

    /// Records a rename done outside svn (e.g. in Finder): `missing` is the
    /// old, now missing path and `renamed` the new, unversioned one. The file
    /// is put back under its old name for a moment and moved with `svn move`,
    /// so its history and any edits are kept.
    pub async fn repair_move(&self, missing: &str, renamed: &str) -> Result<(), SvnError> {
        let old = self.resolve(missing)?;
        let new = self.resolve(renamed)?;
        let _guard = self.lock.lock().await;
        let status = self.status_map().await?;
        let item = |p: &str| status.get(p).map(|s| s.item);
        if item(missing) != Some(ItemStatus::Missing) {
            return Err(SvnError::InvalidPath { path: missing.to_owned(), reason: "is not missing" });
        }
        if item(renamed) != Some(ItemStatus::Unversioned) {
            return Err(SvnError::InvalidPath { path: renamed.to_owned(), reason: "is not an unversioned file" });
        }
        if !old.parent().is_some_and(Path::is_dir) {
            return Err(SvnError::InvalidPath { path: missing.to_owned(), reason: "its folder no longer exists" });
        }
        std::fs::rename(&new, &old)?;
        if let Err(e) = self.svn_move(missing, renamed).await {
            let _ = std::fs::rename(&old, &new);
            return Err(e);
        }
        Ok(())
    }

    /// `svn move --parents -- from@ to`. The destination is taken literally
    /// by svn (no peg revision), so it gets no trailing `@`.
    async fn svn_move(&self, from: &str, to: &str) -> Result<(), SvnError> {
        let src = peg_safe(from);
        self.run(&["move", "--parents", "--", &src, to]).await?;
        Ok(())
    }

    fn validate(&self, paths: &[String]) -> Result<(), SvnError> {
        paths.iter().try_for_each(|p| self.resolve(p).map(drop))
    }

    async fn status_map(&self) -> Result<HashMap<String, FileStatus>, SvnError> {
        Ok(self.status_unlocked().await?.into_iter().map(|s| (s.path.clone(), s)).collect())
    }
}

/// Changelist names: not empty, no surrounding spaces, not starting with
/// `-` (it would read as an option), no control characters.
pub fn validate_changelist_name(name: &str) -> Result<(), SvnError> {
    if name.is_empty() || name.trim() != name || name.starts_with('-') || name.chars().any(char::is_control) {
        return Err(SvnError::InvalidPath {
            path: name.to_owned(),
            reason: "changelist name must not be empty, start with - or contain control characters",
        });
    }
    Ok(())
}

/// Escapes glob characters so an svn:ignore pattern matches exactly one name.
fn escape_glob(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_glob_characters() {
        assert_eq!(escape_glob("a[1]*?.txt"), r"a\[1\]\*\?.txt");
        assert_eq!(escape_glob("보고서 @2.txt"), "보고서 @2.txt");
    }
}
