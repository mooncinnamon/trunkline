//! Revision history: `svn log` pages, search, and per-revision file diffs.

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::model::FileDiff;
use crate::parse::diff::parse_unified;
use crate::{Auth, RunOptions, Svn, SvnError, WorkingCopy, xml};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ChangeAction {
    Added,
    Modified,
    Deleted,
    Replaced,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    File,
    Dir,
    /// Old servers do not report the kind.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChangedPath {
    /// Repository path, e.g. `/trunk/src/main.rs`.
    pub path: String,
    pub action: ChangeAction,
    pub kind: NodeKind,
    pub copy_from_path: Option<String>,
    pub copy_from_revision: Option<u32>,
    /// Properties changed (e.g. merge info on a branch root).
    pub prop_mods: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub revision: u32,
    /// Absent when the server hides it (unreadable revision properties).
    pub author: Option<String>,
    /// ISO 8601 (UTC).
    pub date: Option<String>,
    pub message: String,
    pub changed_paths: Vec<ChangedPath>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LogPage {
    pub entries: Vec<LogEntry>,
    /// Where the next page starts; `None` at the beginning of history.
    pub next_start: Option<u32>,
    /// Revisions examined for this page (more than `entries` when searching).
    pub scanned: u32,
}

#[derive(Debug, Clone, Default)]
pub struct LogQuery<'a> {
    /// Newest revision to include; `None` means HEAD.
    pub start: Option<u32>,
    /// Revisions to fetch for this page.
    pub limit: u32,
    /// Keep only entries whose author, message or a changed path contains
    /// this text (case-insensitive).
    pub search: Option<&'a str>,
}

impl WorkingCopy {
    /// One page of history for the working copy's URL, newest first. Includes
    /// revisions newer than the working copy itself.
    ///
    /// Search filters each fetched page here rather than with `svn log
    /// --search`: svn also filters on the client, and with `--search` the
    /// limit caps revisions scanned, so the next page's start would be lost.
    pub async fn log(&self, query: &LogQuery<'_>, auth: Auth<'_>) -> Result<LogPage, SvnError> {
        let limit = query.limit.max(1);
        let range = match query.start {
            Some(rev) => format!("{rev}:1"),
            None => "HEAD:1".to_owned(),
        };
        let limit_arg = limit.to_string();
        // A network read: deliberately not behind the working copy lock, so a
        // slow server does not block status, diff or commit.
        let result = self
            .svn()
            .run_with(
                ["log", "--xml", "--verbose", "--limit", &limit_arg, "--revision", &range, "."],
                RunOptions { cwd: Some(self.root()), auth },
            )
            .await;
        let out = match result {
            Ok(out) => out,
            // The previous page ended where this path was created, so the
            // path does not exist at `start`: there is no older history.
            Err(e) if query.start.is_some() && e.has_code("E195012") => {
                return Ok(LogPage { entries: Vec::new(), next_start: None, scanned: 0 });
            }
            Err(e) => return Err(e),
        };
        let all = parse_log(&out.stdout)?;

        let scanned = all.len() as u32;
        let next_start = match all.last() {
            Some(last) if scanned == limit && last.revision > 1 => Some(last.revision - 1),
            _ => None,
        };
        let entries = match query.search.map(normalize).filter(|s| !s.is_empty()) {
            Some(needle) => all.into_iter().filter(|e| entry_matches(e, &needle)).collect(),
            None => all,
        };
        Ok(LogPage { entries, next_start, scanned })
    }
}

impl WorkingCopy {
    /// Revisions that `revision` merged in (from `svn log -g`), newest
    /// first, nested merges included. Empty for a revision that merged
    /// nothing. Reverse merges (undoing revisions) are left out.
    pub async fn merged_revisions(&self, revision: u32, auth: Auth<'_>) -> Result<Vec<LogEntry>, SvnError> {
        let info = self.info().await?;
        // Pegged at the working copy's revision so history before a branch
        // was made (on trunk) is found through the copy.
        let target = format!("{}@{}", info.url, info.revision);
        let rev = revision.to_string();
        let out = self
            .svn()
            .run_with(["log", "--xml", "--use-merge-history", "-r", &rev, "--", &target], RunOptions { cwd: None, auth })
            .await?;
        parse_merged(&out.stdout)
    }
}

/// The `<logentry>` elements nested inside the top-level ones of
/// `svn log -g --xml`, flattened.
pub(crate) fn parse_merged(xml_text: &str) -> Result<Vec<LogEntry>, SvnError> {
    fn collect(e: &crate::xml::Element, out: &mut Vec<LogEntry>) {
        for child in e.children_named("logentry") {
            if child.attr("reverse-merge") != Some("true")
                && let Some(revision) = child.attr("revision").and_then(|r| r.parse().ok())
                && !out.iter().any(|o: &LogEntry| o.revision == revision)
            {
                out.push(LogEntry {
                    revision,
                    author: child.child_text("author").map(str::to_owned),
                    date: child.child_text("date").map(str::to_owned),
                    message: child.child_text("msg").unwrap_or_default().to_owned(),
                    changed_paths: Vec::new(),
                });
            }
            collect(child, out);
        }
    }
    let doc = crate::xml::parse(xml_text)?;
    let mut out = Vec::new();
    for top in doc.children_named("logentry") {
        collect(top, &mut out);
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.revision));
    Ok(out)
}

impl Svn {
    /// What `revision` changed in one file. `path` is a repository path from
    /// a log entry. Directories are not diffed: a copied or deleted folder
    /// would produce the whole tree.
    pub async fn revision_diff(
        &self,
        repository_root: &str,
        path: &str,
        revision: u32,
        change: &ChangedPath,
        auth: Auth<'_>,
    ) -> Result<FileDiff, SvnError> {
        let display = path.rsplit('/').next().unwrap_or(path).to_owned();
        if change.kind == NodeKind::Dir {
            return Ok(FileDiff { path: display, ..Default::default() });
        }
        // A deleted file only exists in the revision before.
        let peg = if change.action == ChangeAction::Deleted { revision.saturating_sub(1) } else { revision };
        let url = format!("{}{}@{peg}", repository_root.trim_end_matches('/'), escape_url_path(path));
        let rev = revision.to_string();
        let out = self
            .run_with(["diff", "--internal-diff", "--change", &rev, "--", &url], RunOptions { cwd: None, auth })
            .await?;
        Ok(parse_unified(&display, &out.stdout))
    }
}

/// svn reads `%xx` in URLs as escapes, so a literal `%` (and characters with
/// URL meaning) must be escaped. Non-ASCII and `@` are accepted as-is; the
/// peg revision is appended after this.
pub(crate) fn escape_url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for ch in path.chars() {
        match ch {
            '%' => out.push_str("%25"),
            ' ' => out.push_str("%20"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            c if c.is_ascii_control() => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Lowercase, NFC: paths committed from macOS may be NFD while typed text is NFC.
fn normalize(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

fn entry_matches(entry: &LogEntry, needle: &str) -> bool {
    let hit = |s: &str| normalize(s).contains(needle);
    entry.author.as_deref().is_some_and(hit)
        || hit(&entry.message)
        || entry.revision.to_string() == needle.trim_start_matches('r')
        || entry.changed_paths.iter().any(|p| hit(&p.path))
}

pub(crate) fn parse_log(xml_text: &str) -> Result<Vec<LogEntry>, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut entries = Vec::new();
    for e in doc.children_named("logentry") {
        let Some(revision) = e.attr("revision").and_then(|r| r.parse().ok()) else { continue };
        let changed_paths = e
            .child("paths")
            .map(|paths| {
                paths
                    .children_named("path")
                    .map(|p| ChangedPath {
                        path: p.text().to_owned(),
                        action: match p.attr("action") {
                            Some("A") => ChangeAction::Added,
                            Some("M") => ChangeAction::Modified,
                            Some("D") => ChangeAction::Deleted,
                            Some("R") => ChangeAction::Replaced,
                            _ => ChangeAction::Unknown,
                        },
                        kind: match p.attr("kind") {
                            Some("file") => NodeKind::File,
                            Some("dir") => NodeKind::Dir,
                            _ => NodeKind::Unknown,
                        },
                        copy_from_path: p.attr("copyfrom-path").map(str::to_owned),
                        copy_from_revision: p.attr("copyfrom-rev").and_then(|r| r.parse().ok()),
                        prop_mods: p.attr("prop-mods") == Some("true"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        entries.push(LogEntry {
            revision,
            author: e.child_text("author").map(str::to_owned),
            date: e.child_text("date").map(str::to_owned),
            message: e.child_text("msg").unwrap_or_default().to_owned(),
            changed_paths,
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<log>
<logentry revision="7">
<author>dev</author>
<date>2026-11-30T04:58:15.000000Z</date>
<paths>
<path kind="file" action="M" prop-mods="false" text-mods="true">/trunk/README.txt</path>
<path kind="dir" action="A" copyfrom-path="/trunk" copyfrom-rev="6">/branches/feature</path>
<path action="D">/trunk/old.txt</path>
</paths>
<msg>M2 검증: 체크아웃
두 번째 줄 &amp; 특수문자</msg>
</logentry>
<logentry revision="5"><paths><path kind="file" action="A">/trunk/메모.txt</path></paths></logentry>
</log>"#;

    #[test]
    fn parses_entries_tolerating_missing_fields() {
        let log = parse_log(XML).unwrap();
        assert_eq!(log.len(), 2);
        let e = &log[0];
        assert_eq!((e.revision, e.author.as_deref()), (7, Some("dev")));
        assert_eq!(e.message, "M2 검증: 체크아웃\n두 번째 줄 & 특수문자");
        assert_eq!(e.changed_paths[1].copy_from_path.as_deref(), Some("/trunk"));
        assert_eq!(e.changed_paths[1].copy_from_revision, Some(6));
        assert_eq!(e.changed_paths[1].kind, NodeKind::Dir);
        assert_eq!((e.changed_paths[2].action, e.changed_paths[2].kind), (ChangeAction::Deleted, NodeKind::Unknown));
        // Hidden revision properties: no author, date or message.
        assert_eq!((log[1].author.as_ref(), log[1].date.as_ref(), log[1].message.as_str()), (None, None, ""));
    }

    #[test]
    fn search_matches_author_message_path_and_revision() {
        let log = parse_log(XML).unwrap();
        let m = |q: &str| log.iter().filter(|e| entry_matches(e, &normalize(q))).map(|e| e.revision).collect::<Vec<_>>();
        assert_eq!(m("DEV"), [7]);
        assert_eq!(m("검증"), [7]);
        assert_eq!(m("readme"), [7]);
        assert_eq!(m("r5"), [5]);
        // Path committed from macOS in NFD still matches NFC input.
        let nfd: String = "메모".nfd().collect();
        assert_ne!(nfd, "메모");
        assert_eq!(m(&nfd), [5]);
        assert!(m("없는말").is_empty());
    }

    #[test]
    fn escapes_url_paths() {
        assert_eq!(escape_url_path("/t/a%20b #1?.txt"), "/t/a%2520b%20%231%3F.txt");
        assert_eq!(escape_url_path("/t/한글@2x.txt"), "/t/한글@2x.txt");
    }
}
