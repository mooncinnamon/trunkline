use crate::model::WorkingCopyInfo;
use crate::remote::RemoteInfo;
use crate::{SvnError, xml};

/// Parses `svn info --xml` for a working copy path.
pub(crate) fn parse_info(xml_text: &str) -> Result<WorkingCopyInfo, SvnError> {
    let doc = xml::parse(xml_text)?;
    let entry = doc.child("entry").ok_or_else(|| missing("entry"))?;
    let text = |parent: &xml::Element, name: &str| parent.child_text(name).map(str::to_owned).ok_or_else(|| missing(name));

    let repository = entry.child("repository").ok_or_else(|| missing("repository"))?;
    let wc_info = entry.child("wc-info").ok_or_else(|| missing("wc-info"))?;
    let revision = entry
        .attr("revision")
        .and_then(|r| r.parse().ok())
        .ok_or_else(|| missing("revision"))?;

    Ok(WorkingCopyInfo {
        root: text(wc_info, "wcroot-abspath")?,
        url: text(entry, "url")?,
        repository_root: text(repository, "root")?,
        relative_url: text(entry, "relative-url")?,
        revision,
    })
}

/// Parses `svn info --xml URL`. `revision` there is the latest revision.
pub(crate) fn parse_remote_info(xml_text: &str) -> Result<RemoteInfo, SvnError> {
    let doc = xml::parse(xml_text)?;
    let entry = doc.child("entry").ok_or_else(|| missing("entry"))?;
    let repository = entry.child("repository").ok_or_else(|| missing("repository"))?;
    let text = |parent: &xml::Element, name: &str| parent.child_text(name).map(str::to_owned).ok_or_else(|| missing(name));
    Ok(RemoteInfo {
        url: text(entry, "url")?,
        repository_root: text(repository, "root")?,
        relative_url: text(entry, "relative-url")?,
        revision: entry.attr("revision").and_then(|r| r.parse().ok()).ok_or_else(|| missing("revision"))?,
        is_dir: entry.attr("kind") == Some("dir"),
    })
}

/// Absolute paths of the files svn leaves next to conflicted paths
/// (`a.txt.mine`, `a.txt.r3`, `dir.prej`, …), from `svn info --xml`.
pub(crate) fn parse_conflict_files(xml_text: &str) -> Result<Vec<String>, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut files = Vec::new();
    for entry in doc.children_named("entry") {
        for conflict in entry.children_named("conflict") {
            for c in &conflict.children {
                if matches!(c.name.as_str(), "prev-base-file" | "prev-wc-file" | "cur-base-file" | "prop-file") {
                    files.push(c.text().to_owned());
                }
            }
        }
    }
    Ok(files)
}

fn missing(what: &str) -> SvnError {
    SvnError::Parse(format!("svn info output has no <{what}>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_working_copy_info() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<info>
<entry kind="dir" path="." revision="42">
<url>https://svn.example.com/repo/trunk</url>
<relative-url>^/trunk</relative-url>
<repository><root>https://svn.example.com/repo</root><uuid>u</uuid></repository>
<wc-info><wcroot-abspath>/Users/me/work/트렁크</wcroot-abspath><schedule>normal</schedule></wc-info>
<commit revision="40"><author>kim</author><date>2026-11-30T00:00:00Z</date></commit>
</entry>
</info>"#;
        let info = parse_info(xml).unwrap();
        assert_eq!(info.root, "/Users/me/work/트렁크");
        assert_eq!(info.relative_url, "^/trunk");
        assert_eq!(info.revision, 42);
    }

    #[test]
    fn parses_conflict_files() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<info>
<entry kind="file" path="f.txt" revision="2">
<conflict operation="update" type="text">
<version side="source-left" kind="file" path-in-repos="f.txt" revision="1"/>
<prev-base-file>/w/f.txt.r1</prev-base-file>
<prev-wc-file>/w/f.txt.mine</prev-wc-file>
<cur-base-file>/w/f.txt.r2</cur-base-file>
</conflict>
<conflict operation="update" type="property"><prop-file>/w/f.txt.prej</prop-file></conflict>
</entry>
</info>"#;
        assert_eq!(parse_conflict_files(xml).unwrap(), ["/w/f.txt.r1", "/w/f.txt.mine", "/w/f.txt.r2", "/w/f.txt.prej"]);
    }
}
