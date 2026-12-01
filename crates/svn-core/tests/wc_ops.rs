//! Update, check remote, revert, add, delete, ignore and cleanup against
//! throwaway `file://` repositories. A second working copy plays "someone
//! else" committing to the server.
mod common;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use common::*;
use svn_core::{Auth, ItemStatus, WorkingCopy};

struct Fixture {
    _tmp: tempfile::TempDir,
    /// The working copy under test.
    wc: PathBuf,
    /// Another checkout, used to commit changes "from elsewhere".
    other: PathBuf,
}

/// Revision 1: `f.txt`, `g.txt`, `d/h.txt`, `m.txt`.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let url = create_repo(tmp.path());
    let wc = checkout(&url, tmp.path(), "wc");
    write(&wc.join("f.txt"), "1\n");
    write(&wc.join("g.txt"), "g\n");
    write(&wc.join("m.txt"), "m\n");
    write(&wc.join("d/h.txt"), "h\n");
    sh_svn(&wc, &["add", "-q", "f.txt", "g.txt", "m.txt", "d"]);
    sh_svn(&wc, &["commit", "-q", "-m", "initial"]);
    sh_svn(&wc, &["update", "-q"]);
    let other = checkout(&url, tmp.path(), "other");
    Fixture { _tmp: tmp, wc, other }
}

/// Commits from the other working copy: modifies f.txt and d/h.txt, deletes
/// g.txt, adds new.txt (revision 2).
fn commit_elsewhere(f: &Fixture) {
    write(&f.other.join("f.txt"), "1\n2\n");
    write(&f.other.join("d/h.txt"), "h\nh2\n");
    write(&f.other.join("new.txt"), "new\n");
    sh_svn(&f.other, &["add", "-q", "new.txt"]);
    sh_svn(&f.other, &["rm", "-q", "g.txt"]);
    sh_svn(&f.other, &["commit", "-q", "-m", "elsewhere"]);
}

async fn open(f: &Fixture) -> WorkingCopy {
    WorkingCopy::open(svn(), &f.wc).await.unwrap().0
}

async fn status_map(wc: &WorkingCopy) -> HashMap<String, ItemStatus> {
    wc.status().await.unwrap().into_iter().map(|s| (s.path, s.item)).collect()
}

fn strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| p.to_string()).collect()
}

#[tokio::test]
async fn check_remote_lists_incoming_changes_without_touching_files() {
    let f = fixture();
    commit_elsewhere(&f);
    write(&f.wc.join("f.txt"), "1\nlocal\n");
    let wc = open(&f).await;

    let remote = wc.check_remote(Auth::default()).await.unwrap();
    assert_eq!(remote.head_revision, Some(2));
    let mut got: Vec<_> = remote.changes.iter().map(|c| (c.path.as_str(), c.remote, c.local)).collect();
    got.sort_by_key(|c| c.0);
    assert_eq!(
        got,
        [
            ("d/h.txt", ItemStatus::Modified, ItemStatus::Normal),
            ("f.txt", ItemStatus::Modified, ItemStatus::Modified),
            ("g.txt", ItemStatus::Deleted, ItemStatus::Normal),
            ("new.txt", ItemStatus::Added, ItemStatus::None),
        ]
    );
    assert!(f.wc.join("g.txt").exists(), "check_remote must not change the working copy");
    assert_eq!(wc.info().await.unwrap().revision, 1);
}

#[tokio::test]
async fn update_reports_changes_restores_missing_and_leaves_conflicts() {
    let f = fixture();
    commit_elsewhere(&f);
    write(&f.wc.join("f.txt"), "1\nlocal\n");
    fs::remove_file(f.wc.join("m.txt")).unwrap();
    let wc = open(&f).await;

    let mut seen = Vec::new();
    let result = wc.update(Auth::default(), &mut |p| seen.push(p.to_owned())).await.unwrap();
    assert_eq!(result.revision, Some(2));
    assert_eq!(result.conflicts, ["f.txt"]);
    assert_eq!(result.restored, 1);
    assert_eq!(result.changed, 3, "{result:?}"); // g.txt deleted, d/h.txt updated, new.txt added
    assert!(seen.iter().any(|p| p == "new.txt"), "{seen:?}");
    assert!(f.wc.join("m.txt").exists());
    assert_eq!(wc.info().await.unwrap().revision, 2);

    // The conflict shows up, but svn's scratch files (f.txt.mine, f.txt.r1,
    // f.txt.r2) do not, so they can never be committed by accident.
    let status = status_map(&wc).await;
    assert_eq!(status, HashMap::from([("f.txt".to_string(), ItemStatus::Conflicted)]));
    assert!(f.wc.join("f.txt.mine").exists());

    // Nothing more to fetch.
    let again = wc.update(Auth::default(), &mut |_| {}).await.unwrap();
    assert_eq!((again.revision, again.changed, again.conflicts.len()), (Some(2), 0, 0));
}

#[tokio::test]
async fn revert_discards_each_kind_of_change() {
    let f = fixture();
    write(&f.wc.join("f.txt"), "changed\n");
    fs::remove_file(f.wc.join("m.txt")).unwrap();
    sh_svn(&f.wc, &["rm", "-q", "g.txt"]);
    write(&f.wc.join("nd/x.txt"), "x\n");
    sh_svn(&f.wc, &["add", "-q", "nd"]);
    write(&f.wc.join("keep.txt"), "unversioned\n");
    let wc = open(&f).await;

    // An added folder takes its children with it; unversioned files stay.
    wc.revert(&strings(&["f.txt", "m.txt", "g.txt", "nd", "keep.txt"])).await.unwrap();
    let status = status_map(&wc).await;
    assert_eq!(
        status,
        HashMap::from([
            ("nd".to_string(), ItemStatus::Unversioned),
            ("keep.txt".to_string(), ItemStatus::Unversioned),
        ])
    );
    assert_eq!(fs::read_to_string(f.wc.join("f.txt")).unwrap(), "1\n");
    assert!(f.wc.join("m.txt").exists() && f.wc.join("g.txt").exists());
    assert!(f.wc.join("nd/x.txt").exists(), "reverting an add keeps the file");
}

#[tokio::test]
async fn revert_of_folder_property_change_keeps_children() {
    let f = fixture();
    sh_svn(&f.wc, &["propset", "-q", "custom", "v", "d"]);
    write(&f.wc.join("d/h.txt"), "child change\n");
    let wc = open(&f).await;

    wc.revert(&strings(&["d"])).await.unwrap();
    let status = status_map(&wc).await;
    assert_eq!(status, HashMap::from([("d/h.txt".to_string(), ItemStatus::Modified)]));
}

#[tokio::test]
async fn add_and_delete() {
    let f = fixture();
    write(&f.wc.join("새 폴더/a@b.txt"), "a\n");
    write(&f.wc.join("f.txt"), "local change\n");
    let wc = open(&f).await;

    // Versioned paths are skipped by add.
    wc.add(&strings(&["새 폴더", "f.txt"])).await.unwrap();
    let status = status_map(&wc).await;
    assert_eq!(status["새 폴더"], ItemStatus::Added);
    assert_eq!(status["새 폴더/a@b.txt"], ItemStatus::Added);
    assert_eq!(status["f.txt"], ItemStatus::Modified);

    // --force: modified files can be deleted too.
    wc.delete(&strings(&["f.txt", "d"])).await.unwrap();
    let status = status_map(&wc).await;
    assert_eq!(status["f.txt"], ItemStatus::Deleted);
    assert_eq!(status["d"], ItemStatus::Deleted);
    // `status --xml` lists a deleted folder without its children.
    assert!(!status.contains_key("d/h.txt"));
    assert!(!f.wc.join("f.txt").exists());

    // Paths outside the working copy are refused before running svn.
    assert!(wc.delete(&strings(&["../x"])).await.is_err());
}

#[tokio::test]
async fn ignore_by_name_and_extension() {
    let f = fixture();
    write(&f.wc.join("d/로그 [1].txt"), "x\n");
    write(&f.wc.join("d/also.txt"), "x\n");
    write(&f.wc.join("build.log"), "x\n");
    write(&f.wc.join("other.log"), "x\n");
    let wc = open(&f).await;

    assert_eq!(wc.ignore("d/로그 [1].txt", false).await.unwrap(), "d");
    assert_eq!(wc.ignore("build.log", true).await.unwrap(), "");
    // Ignoring the same name twice does not duplicate the pattern.
    wc.ignore("d/로그 [1].txt", false).await.unwrap();

    let status = status_map(&wc).await;
    assert_eq!(
        status,
        HashMap::from([
            ("d".to_string(), ItemStatus::Normal), // property change only
            (".".to_string(), ItemStatus::Normal),
            ("d/also.txt".to_string(), ItemStatus::Unversioned),
        ])
    );
    let props = sh_svn(&f.wc, &["propget", "svn:ignore", "d"]);
    assert_eq!(props.trim_end(), r"로그 \[1\].txt");
    assert_eq!(sh_svn(&f.wc, &["propget", "svn:ignore", "."]).trim_end(), "*.log");

    assert!(wc.ignore("d/also", true).await.is_err(), "no extension");
}

#[tokio::test]
async fn cleanup_releases_a_stale_lock() {
    let f = fixture();
    // `svn lock`-style working-copy lock left behind by an interrupted command.
    let db = f.wc.join(".svn/wc.db");
    let status = std::process::Command::new("sqlite3")
        .arg(&db)
        .arg("INSERT INTO WC_LOCK (wc_id, local_dir_relpath, locked_levels) VALUES (1, '', -1);")
        .status();
    if !status.is_ok_and(|s| s.success()) {
        eprintln!("sqlite3 not available; skipping");
        return;
    }
    let wc = open(&f).await;
    write(&f.wc.join("n.txt"), "n\n");
    let err = wc.add(&strings(&["n.txt"])).await.unwrap_err();
    assert!(err.has_code("E155004"), "{err:?}");

    wc.cleanup().await.unwrap();
    wc.add(&strings(&["n.txt"])).await.unwrap();
    assert_eq!(status_map(&wc).await["n.txt"], ItemStatus::Added);
}

#[tokio::test]
async fn busy_while_an_operation_runs() {
    let f = fixture();
    let wc = open(&f).await;
    assert!(!wc.is_busy());
    let (busy_during, _) = tokio::join!(
        async {
            tokio::task::yield_now().await;
            wc.is_busy()
        },
        wc.status()
    );
    // The status call takes the lock before its first await point.
    assert!(busy_during);
    assert!(!wc.is_busy());
}

/// Files in a changelist stay in the status list (svn reports them apart
/// from the rest), can be moved between lists and committed.
#[tokio::test]
async fn changelists_are_listed_moved_and_committed() {
    let f = fixture();
    let wc = WorkingCopy::open(svn(), &f.wc).await.unwrap().0;
    write(&f.wc.join("f.txt"), "changed\n");
    write(&f.wc.join("-m.txt"), "new\n");
    write(&f.wc.join("g.txt"), "g2\n");

    let paths = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // Folders and unversioned files are skipped; a clean file is accepted.
    let n = wc.set_changelist(&paths(&["f.txt", "d", "-m.txt", "m.txt"]), Some("작업 1")).await.unwrap();
    assert_eq!(n, 2);
    assert!(wc.set_changelist(&paths(&["f.txt"]), Some("-x")).await.is_err());

    let lists: HashMap<String, Option<String>> = wc.status().await.unwrap().into_iter().map(|s| (s.path, s.changelist)).collect();
    assert_eq!(lists.get("f.txt"), Some(&Some("작업 1".to_string())), "{lists:?}");
    assert_eq!(lists.get("g.txt"), Some(&None));
    assert_eq!(lists.get("-m.txt"), Some(&None));
    // A clean file in a changelist has no change to show.
    assert!(!lists.contains_key("m.txt"), "{lists:?}");

    wc.set_changelist(&paths(&["m.txt"]), None).await.unwrap();
    let rev = wc.commit(&paths(&["f.txt"]), "from a changelist", Auth::default()).await.unwrap().revision;
    assert_eq!(rev, Some(2));
    let left: Vec<String> = wc.status().await.unwrap().into_iter().map(|s| s.path).collect();
    assert!(!left.contains(&"f.txt".to_string()) && left.contains(&"g.txt".to_string()), "{left:?}");
}
