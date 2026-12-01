use crate::model::{FileStatus, ItemStatus, PropStatus, RemoteChange, RemoteStatus};
use crate::{SvnError, xml};

/// Parses `svn status --xml` run from the working copy root with target `.`,
/// so entry paths are already relative. `is_dir` is filled in by the caller.
pub(crate) fn parse_status(xml_text: &str) -> Result<Vec<FileStatus>, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut out = Vec::new();

    for (entry, changelist) in entries(&doc) {
        let Some(path) = entry.attr("path") else { continue };
        let Some(wc) = entry.child("wc-status") else { continue };

        let status = FileStatus {
            path: path.to_owned(),
            item: wc.attr("item").map(ItemStatus::parse).unwrap_or(ItemStatus::Unknown),
            props: wc.attr("props").map(PropStatus::parse).unwrap_or(PropStatus::None),
            tree_conflicted: wc.attr("tree-conflicted") == Some("true"),
            is_dir: false,
            changelist: changelist.map(str::to_owned),
            moved_from: wc.attr("moved-from").map(str::to_owned),
            moved_to: wc.attr("moved-to").map(str::to_owned),
        };
        if is_interesting(&status) {
            out.push(status);
        }
    }
    Ok(out)
}

/// Every `<entry>` with its changelist. svn lists paths that are in a
/// changelist under `<changelist name="…">`, a sibling of `<target>`, not
/// inside the target.
fn entries(doc: &xml::Element) -> impl Iterator<Item = (&xml::Element, Option<&str>)> {
    let plain = doc.children_named("target").flat_map(|t| t.children_named("entry").map(|e| (e, None)));
    let listed = doc
        .children_named("changelist")
        .flat_map(|c| c.children_named("entry").map(move |e| (e, c.attr("name"))));
    plain.chain(listed)
}

/// Parses `svn status --show-updates --xml` (run like [`parse_status`]),
/// keeping only paths the server has changed. `is_dir(path)` tells whether a
/// path is a local folder: a folder reported as merely `modified` (its list of
/// children changed) is dropped, because those children are listed themselves.
pub(crate) fn parse_remote_status(xml_text: &str, is_dir: impl Fn(&str) -> bool) -> Result<RemoteStatus, SvnError> {
    let doc = xml::parse(xml_text)?;
    let mut out = RemoteStatus::default();

    for target in doc.children_named("target") {
        if let Some(rev) = target.child("against").and_then(|a| a.attr("revision")) {
            out.head_revision = rev.parse().ok();
        }
    }
    for (entry, _) in entries(&doc) {
        let (Some(path), Some(repos)) = (entry.attr("path"), entry.child("repos-status")) else { continue };
        let remote = repos.attr("item").map(ItemStatus::parse).unwrap_or(ItemStatus::None);
        let remote_props = repos.attr("props") == Some("modified");
        let item_changed = matches!(remote, ItemStatus::Modified | ItemStatus::Added | ItemStatus::Deleted | ItemStatus::Replaced);
        if !(item_changed || remote_props) || (remote == ItemStatus::Modified && !remote_props && is_dir(path)) {
            continue;
        }
        let local = entry
            .child("wc-status")
            .and_then(|w| w.attr("item"))
            .map(ItemStatus::parse)
            .unwrap_or(ItemStatus::None);
        out.changes.push(RemoteChange { path: path.to_owned(), remote, remote_props, local });
    }
    Ok(out)
}

/// Drops entries with nothing to act on (e.g. listed only because they are
/// switched or locked) and externals, which are separate working copies.
fn is_interesting(s: &FileStatus) -> bool {
    let item_changed = !matches!(
        s.item,
        ItemStatus::Normal | ItemStatus::None | ItemStatus::External | ItemStatus::Ignored
    );
    item_changed || s.tree_conflicted || matches!(s.props, PropStatus::Modified | PropStatus::Conflicted)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<status>
<target path=".">
<entry path="a.txt"><wc-status item="modified" revision="1" props="none"><commit revision="1"><author>me</author></commit></wc-status></entry>
<entry path="m.txt"><wc-status item="missing" revision="1" props="none"></wc-status></entry>
<entry path="dir"><wc-status item="normal" revision="1" props="modified"></wc-status></entry>
<entry path="switched"><wc-status item="normal" revision="1" props="none" switched="true"></wc-status></entry>
<entry path="ext"><wc-status item="external" props="none"></wc-status></entry>
<entry path="tc.txt"><wc-status item="normal" props="none" tree-conflicted="true"></wc-status></entry>
<entry path="한글 파일.txt"><wc-status props="none" item="unversioned"></wc-status></entry>
</target>
</status>"#;

    #[test]
    fn parses_and_filters_entries() {
        let list = parse_status(XML).unwrap();
        let paths: Vec<_> = list.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "m.txt", "dir", "tc.txt", "한글 파일.txt"]);
        assert_eq!(list[0].item, ItemStatus::Modified);
        assert_eq!(list[1].item, ItemStatus::Missing);
        assert_eq!(list[2].props, PropStatus::Modified);
        assert!(list[3].tree_conflicted && !list[3].is_committable());
        assert_eq!(list[4].item, ItemStatus::Unversioned);
    }

    #[test]
    fn empty_status() {
        let xml = r#"<?xml version="1.0"?><status><target path="."></target></status>"#;
        assert!(parse_status(xml).unwrap().is_empty());
    }

    #[test]
    fn parses_remote_changes() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<status><target path=".">
<entry path="d/h.txt"><wc-status props="none" item="normal" revision="1"></wc-status><repos-status item="modified" props="none"></repos-status></entry>
<entry path="f.txt"><wc-status item="modified" revision="1" props="none"></wc-status><repos-status item="modified" props="none"></repos-status></entry>
<entry path="unv.txt"><wc-status item="unversioned" props="none"></wc-status></entry>
<entry path="new.txt"><wc-status item="none" props="none"></wc-status><repos-status item="added" props="none"></repos-status></entry>
<entry path="d"><wc-status item="normal" revision="1" props="none"></wc-status><repos-status item="modified" props="none"></repos-status></entry>
<entry path="."><wc-status props="none" item="normal" revision="1"></wc-status><repos-status props="modified" item="modified"></repos-status></entry>
<against revision="2"/>
</target></status>"#;
        let r = parse_remote_status(xml, |p| p == "d" || p == ".").unwrap();
        assert_eq!(r.head_revision, Some(2));
        let got: Vec<_> = r.changes.iter().map(|c| (c.path.as_str(), c.remote, c.local)).collect();
        assert_eq!(
            got,
            [
                ("d/h.txt", ItemStatus::Modified, ItemStatus::Normal),
                ("f.txt", ItemStatus::Modified, ItemStatus::Modified),
                ("new.txt", ItemStatus::Added, ItemStatus::None),
                (".", ItemStatus::Modified, ItemStatus::Normal),
            ]
        );
        assert!(r.changes[3].remote_props);
    }

    #[test]
    fn includes_entries_in_changelists() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><status><target path="."><entry path="g.txt"><wc-status item="added" revision="-1" props="none"></wc-status></entry></target><changelist name="작업1"><entry path="f.txt"><wc-status item="modified" revision="2" props="none"></wc-status></entry></changelist></status>"#;
        let list = parse_status(xml).unwrap();
        let got: Vec<_> = list.iter().map(|s| (s.path.as_str(), s.changelist.as_deref())).collect();
        assert_eq!(got, [("g.txt", None), ("f.txt", Some("작업1"))]);

        let remote = r#"<status><target path="."><against revision="5"/></target><changelist name="c"><entry path="f.txt"><wc-status item="modified" props="none"/><repos-status item="modified" props="none"/></entry></changelist></status>"#;
        let r = parse_remote_status(remote, |_| false).unwrap();
        assert_eq!((r.head_revision, r.changes.len()), (Some(5), 1));
    }
}
