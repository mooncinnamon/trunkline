mod common;

use std::collections::HashMap;
use std::fs;

use common::*;
use svn_core::{DiffLineKind, ItemStatus, SvnError, WorkingCopy};

/// Repository with one committed revision: `a.txt`, `m.txt`, `dir/b.txt`.
struct Fixture {
    _tmp: tempfile::TempDir,
    url: String,
    wc: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let url = create_repo(tmp.path());
    let wc = checkout(&url, tmp.path(), "wc");
    write(&wc.join("a.txt"), "one\ntwo\nthree\n");
    write(&wc.join("m.txt"), "missing soon\n");
    write(&wc.join("dir/b.txt"), "b\n");
    sh_svn(&wc, &["add", "-q", "a.txt", "m.txt", "dir"]);
    sh_svn(&wc, &["commit", "-q", "-m", "initial"]);
    sh_svn(&wc, &["update", "-q"]);
    Fixture { _tmp: tmp, url, wc }
}

async fn open(f: &Fixture) -> WorkingCopy {
    WorkingCopy::open(svn(), &f.wc).await.unwrap().0
}

async fn status_map(wc: &WorkingCopy) -> HashMap<String, ItemStatus> {
    wc.status().await.unwrap().into_iter().map(|s| (s.path, s.item)).collect()
}

#[tokio::test]
async fn open_from_subfolder_reports_root() {
    let f = fixture();
    let (wc, info) = WorkingCopy::open(svn(), &f.wc.join("dir")).await.unwrap();
    assert_eq!(wc.root(), f.wc);
    assert_eq!(info.url, f.url);
    assert_eq!(info.relative_url, "^/");
    assert_eq!(info.revision, 1);
}

#[tokio::test]
async fn open_non_working_copy_fails_with_code() {
    let tmp = tempfile::tempdir().unwrap();
    let err = WorkingCopy::open(svn(), tmp.path()).await.unwrap_err();
    assert!(err.has_code("E155007"), "{err:?}");
}

#[tokio::test]
async fn status_lists_changes() {
    let f = fixture();
    write(&f.wc.join("a.txt"), "one\nTWO\nthree\n");
    fs::remove_file(f.wc.join("m.txt")).unwrap();
    write(&f.wc.join("newdir/n.txt"), "n\n");
    write(&f.wc.join("u.txt"), "u\n");

    let wc = open(&f).await;
    let list = wc.status().await.unwrap();
    let map: HashMap<_, _> = list.iter().map(|s| (s.path.as_str(), s)).collect();
    assert_eq!(map["a.txt"].item, ItemStatus::Modified);
    assert_eq!(map["m.txt"].item, ItemStatus::Missing);
    assert_eq!(map["u.txt"].item, ItemStatus::Unversioned);
    assert_eq!(map["newdir"].item, ItemStatus::Unversioned);
    assert!(map["newdir"].is_dir);
    assert!(!map.contains_key("newdir/n.txt"), "unversioned folder is one entry");
    assert_eq!(list.len(), 4);
}

#[tokio::test]
async fn diffs_for_each_kind_of_change() {
    let f = fixture();
    write(&f.wc.join("a.txt"), "one\nTWO\nthree\n");
    write(&f.wc.join("u.txt"), "new\nfile\n");
    write(&f.wc.join("icon@2x.txt"), "at sign\n");
    fs::remove_file(f.wc.join("m.txt")).unwrap();
    let wc = open(&f).await;

    let d = wc.diff("a.txt").await.unwrap();
    let kinds: Vec<_> = d.hunks[0].lines.iter().map(|l| l.kind).collect();
    use DiffLineKind::*;
    assert_eq!(kinds, [Context, Removed, Added, Context]);

    let d = wc.diff("u.txt").await.unwrap();
    assert_eq!(d.hunks[0].lines.len(), 2);
    assert!(d.hunks[0].lines.iter().all(|l| l.kind == Added));

    let d = wc.diff("icon@2x.txt").await.unwrap();
    assert_eq!(d.hunks[0].lines[0].text, "at sign");

    // A missing file has no working text; svn reports no diff for it.
    let d = wc.diff("m.txt").await.unwrap();
    assert!(!d.binary);
}

#[tokio::test]
async fn commit_selected_changes_only() {
    let f = fixture();
    write(&f.wc.join("a.txt"), "changed\n");
    fs::remove_file(f.wc.join("m.txt")).unwrap();
    write(&f.wc.join("newdir/sub/deep.txt"), "deep\n");
    write(&f.wc.join("icon@2x.txt"), "at\n");
    write(&f.wc.join("한글 파일.txt"), "한글\n");
    write(&f.wc.join("keep-local.txt"), "not selected\n");
    write(&f.wc.join("dir/b.txt"), "not selected either\n");

    let wc = open(&f).await;
    let paths: Vec<String> = ["a.txt", "m.txt", "newdir", "icon@2x.txt", "한글 파일.txt"].map(String::from).into();
    let result = wc.commit(&paths, "커밋 메시지 & <특수문자>", Default::default()).await.unwrap();
    assert_eq!(result.revision, Some(2));

    let after = status_map(&wc).await;
    assert_eq!(after.len(), 2, "only unselected changes remain: {after:?}");
    assert_eq!(after["keep-local.txt"], ItemStatus::Unversioned);
    assert_eq!(after["dir/b.txt"], ItemStatus::Modified);

    let listing = sh_svn(&f.wc, &["list", "-R", &f.url]);
    for p in ["newdir/sub/deep.txt", "icon@2x.txt", "한글 파일.txt"] {
        assert!(listing.contains(p), "{p} missing from repository listing:\n{listing}");
    }
    assert!(!listing.lines().any(|l| l == "m.txt"));
    let log = sh_svn(&f.wc, &["log", "-r", "2", &f.url]);
    assert!(log.contains("커밋 메시지 & <특수문자>"));
}

#[tokio::test]
async fn commit_file_in_previously_added_folder_includes_parent() {
    let f = fixture();
    write(&f.wc.join("pre/x.txt"), "x\n");
    write(&f.wc.join("pre/y.txt"), "y\n");
    sh_svn(&f.wc, &["add", "-q", "pre"]);

    let wc = open(&f).await;
    wc.commit(&["pre/x.txt".to_string()], "only x", Default::default()).await.unwrap();

    let after = status_map(&wc).await;
    assert_eq!(after.get("pre/y.txt"), Some(&ItemStatus::Added), "unselected sibling stays added");
    assert!(!after.contains_key("pre"));
}

#[tokio::test]
async fn failed_commit_undoes_add() {
    let f = fixture();
    // Another working copy commits a change to a.txt first.
    let other = checkout(&f.url, f._tmp.path(), "other");
    write(&other.join("a.txt"), "theirs\n");
    sh_svn(&other, &["commit", "-q", "-m", "theirs"]);

    write(&f.wc.join("a.txt"), "mine\n");
    write(&f.wc.join("u.txt"), "new\n");
    let wc = open(&f).await;
    let err = wc.commit(&["a.txt".to_string(), "u.txt".to_string()], "conflicting", Default::default()).await.unwrap_err();
    assert!(matches!(err, SvnError::CommandFailed { .. }), "{err:?}");

    let after = status_map(&wc).await;
    assert_eq!(after["u.txt"], ItemStatus::Unversioned, "add was rolled back");
    assert_eq!(after["a.txt"], ItemStatus::Modified);
}

#[tokio::test]
async fn rejects_paths_outside_working_copy_and_unchanged_paths() {
    let f = fixture();
    let wc = open(&f).await;
    for bad in ["../escape.txt", "/etc/passwd", "", "dir/../../x"] {
        let err = wc.diff(bad).await.unwrap_err();
        assert!(matches!(err, SvnError::InvalidPath { .. }), "{bad}: {err:?}");
    }
    let err = wc.commit(&["a.txt".to_string()], "nothing changed", Default::default()).await.unwrap_err();
    assert!(matches!(err, SvnError::NotCommittable { .. }), "{err:?}");
}
