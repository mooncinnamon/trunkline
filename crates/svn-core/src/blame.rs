//! Who last changed each line of a file (`svn blame`), for a working-copy
//! file (local edits included) or a file at a revision on the server.

use serde::Serialize;

use crate::log::escape_url_path;
use crate::working_copy::peg_safe;
use crate::{Auth, RunOptions, Svn, SvnError, WorkingCopy, xml};

/// Files larger than this are not blamed (svn would fetch every revision).
pub const MAX_BLAME_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BlameLine {
    pub line: u32,
    /// `None` for a line changed locally and not committed yet.
    pub revision: Option<u32>,
    pub author: Option<String>,
    /// ISO 8601, as svn reports it.
    pub date: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Blame {
    pub path: String,
    pub lines: Vec<BlameLine>,
    /// Binary content: no lines.
    pub binary: bool,
    /// Larger than [`MAX_BLAME_BYTES`]: no lines.
    pub too_large: bool,
    /// The file changed while it was being blamed; lines may not line up.
    pub out_of_date: bool,
}

impl WorkingCopy {
    /// Blame of a working-copy file as it is on disk: lines edited locally
    /// have no revision. Reads history from the server, so it takes `auth`
    /// and deliberately does not hold the working-copy lock.
    pub async fn blame(&self, rel: &str, auth: Auth<'_>) -> Result<Blame, SvnError> {
        let abs = self.resolve(rel)?;
        let mut blame = Blame { path: rel.to_owned(), ..Default::default() };
        if tokio::fs::metadata(&abs).await?.len() > MAX_BLAME_BYTES {
            blame.too_large = true;
            return Ok(blame);
        }
        let content = tokio::fs::read(&abs).await?;
        if is_binary(&content) {
            blame.binary = true;
            return Ok(blame);
        }
        let target = peg_safe(rel);
        let out = self
            .svn()
            .run_with(["blame", "--xml", "--force", "--", &target], RunOptions { cwd: Some(self.root()), auth })
            .await?;
        fill(&mut blame, &out.stdout, &content)?;
        Ok(blame)
    }
}

impl Svn {
    /// Blame of the file at repository path `path` as of `revision`.
    pub async fn blame_at(&self, repository_root: &str, path: &str, revision: u32, auth: Auth<'_>) -> Result<Blame, SvnError> {
        let display = path.rsplit('/').next().unwrap_or(path).to_owned();
        let mut blame = Blame { path: display, ..Default::default() };
        let url = format!("{}{}@{revision}", repository_root.trim_end_matches('/'), escape_url_path(path));

        // The runner reads stdout as (lossy) UTF-8 lines; enough to show text
        // and to spot NUL bytes.
        let content = self.run_with(["cat", "--", &url], RunOptions { cwd: None, auth }).await?.stdout.into_bytes();
        if content.len() as u64 > MAX_BLAME_BYTES {
            blame.too_large = true;
            return Ok(blame);
        }
        if is_binary(&content) {
            blame.binary = true;
            return Ok(blame);
        }
        let out = self.run_with(["blame", "--xml", "--force", "--", &url], RunOptions { cwd: None, auth }).await?;
        fill(&mut blame, &out.stdout, &content)?;
        Ok(blame)
    }
}

/// NUL in the first 8KB, as git and svn's own heuristics do.
fn is_binary(content: &[u8]) -> bool {
    content.iter().take(8192).any(|&b| b == 0)
}

/// Pairs svn's per-line entries with the file's own lines.
fn fill(blame: &mut Blame, xml_text: &str, content: &[u8]) -> Result<(), SvnError> {
    let text = String::from_utf8_lossy(content);
    let lines: Vec<&str> = text.split_inclusive('\n').map(|l| l.trim_end_matches(['\n', '\r'])).collect();
    let entries = parse_blame(xml_text)?;
    blame.out_of_date = entries.len() != lines.len();
    blame.lines = entries
        .into_iter()
        .zip(lines)
        .map(|(mut e, l)| {
            e.text = l.to_owned();
            e
        })
        .collect();
    Ok(())
}

/// Parses `svn blame --xml`; `text` is left empty.
pub(crate) fn parse_blame(xml_text: &str) -> Result<Vec<BlameLine>, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut out = Vec::new();
    for target in doc.children_named("target") {
        for entry in target.children_named("entry") {
            let line = entry.attr("line-number").and_then(|n| n.parse().ok()).unwrap_or(out.len() as u32 + 1);
            let commit = entry.child("commit");
            out.push(BlameLine {
                line,
                revision: commit.and_then(|c| c.attr("revision")).and_then(|r| r.parse().ok()),
                author: commit.and_then(|c| c.child_text("author")).map(str::to_owned),
                date: commit.and_then(|c| c.child_text("date")).map(str::to_owned),
                text: String::new(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_entries_with_lines() {
        let xml = r#"<?xml version="1.0"?><blame><target path="a.txt">
<entry line-number="1"><commit revision="2"><author>kim</author><date>2026-11-30T01:02:03.000000Z</date></commit></entry>
<entry line-number="2"></entry>
</target></blame>"#;
        let mut b = Blame::default();
        fill(&mut b, xml, b"one\r\nlocal").unwrap();
        assert!(!b.out_of_date);
        assert_eq!(b.lines[0].revision, Some(2));
        assert_eq!(b.lines[0].author.as_deref(), Some("kim"));
        assert_eq!(b.lines[0].text, "one");
        assert_eq!((b.lines[1].revision, b.lines[1].text.as_str()), (None, "local"));

        let mut b = Blame::default();
        fill(&mut b, xml, b"only one\n").unwrap();
        assert!(b.out_of_date);
    }

    #[test]
    fn detects_binary() {
        assert!(is_binary(b"PNG\0\x01"));
        assert!(!is_binary("한글\n".as_bytes()));
    }
}
