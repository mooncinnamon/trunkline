//! Renames and moves (`svn move`), including renames done outside svn.
mod common;

use std::fs;
use std::path::PathBuf;

use common::*;
use svn_core::{Auth, ItemStatus, SvnError, WorkingCopy};

struct Fixture {
    _tmp: tempfile::TempDir,
    url: String,
    wc: PathBuf,
}

/// r1: `a.txt`, `q@.txt`, `d/x.txt`.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let url = create_repo(tmp.path());
    let wc = checkout(&url, tmp.path(), "wc");
    write(&wc.join("a.txt"), "a\n");
    write(&wc.join("q@.txt"), "q\n");
    write(&wc.join("d/x.txt"), "x\n");
    sh_svn(&wc, &["add", "-q", "a.txt", "q@.txt@", "d"]);
    sh_svn(&wc, &["commit", "-q", "-m", "initial"]);
    sh_svn(&wc, &["update", "-q"]);
    Fixture { _tmp: tmp, url, wc }
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// Changed paths of the latest revision, as `svn log -v` prints them.
fn last_log(f: &Fixture) -> String {
    sh_svn(&f.wc, &["log", "-v", "-r", "HEAD", &f.url])
}

#[tokio::test]
async fn renames_and_commits_both_sides_together() {
    let f = fixture();
    let wc = WorkingCopy::open(svn(), &f.wc).await.unwrap().0;

    wc.rename("q@.txt", "새 폴더/r@.txt").await.unwrap();
    let st = wc.status().await.unwrap();
    let new = st.iter().find(|s| s.path == "새 폴더/r@.txt").expect("new side listed");
    assert_eq!(new.moved_from.as_deref(), Some("q@.txt"));
    assert!(st.iter().any(|s| s.path == "q@.txt" && s.moved_to.as_deref() == Some("새 폴더/r@.txt")));

    // Checking only the new name commits the old one (and the new folder) too.
    let rev = wc.commit(&s(&["새 폴더/r@.txt"]), "rename", Auth::default()).await.unwrap().revision;
    assert_eq!(rev, Some(2));
    assert!(wc.status().await.unwrap().is_empty());
    let log = last_log(&f);
    assert!(log.contains("D /q@.txt") && log.contains("/새 폴더/r@.txt (from /q@.txt:1)"), "{log}");

    // An existing destination is refused (svn would move into it).
    let err = wc.rename("a.txt", "d").await.unwrap_err();
    assert!(matches!(err, SvnError::AlreadyExists { .. }), "{err:?}");

    // Letter case only.
    wc.rename("a.txt", "A.txt").await.unwrap();
    let st = wc.status().await.unwrap();
    assert!(st.iter().any(|s| s.path == "A.txt" && s.moved_from.as_deref() == Some("a.txt")), "{st:?}");
    wc.commit(&s(&["A.txt"]), "case", Auth::default()).await.unwrap();
    assert!(last_log(&f).contains("/A.txt (from /a.txt:"));
}

#[tokio::test]
async fn folder_rename_with_an_edited_child_and_revert_of_one_side() {
    let f = fixture();
    let wc = WorkingCopy::open(svn(), &f.wc).await.unwrap().0;

    write(&f.wc.join("d/x.txt"), "x\nedited\n");
    wc.rename("d", "e").await.unwrap();
    // Reverting just the new side brings the old folder back too.
    wc.revert(&s(&["e"])).await.unwrap();
    let left: Vec<_> = wc.status().await.unwrap().into_iter().map(|s| (s.path, s.item)).collect();
    assert!(left.iter().all(|(p, _)| !p.starts_with('e')), "{left:?}");
    assert!(f.wc.join("d/x.txt").is_file());

    // (The revert discarded the edit too.)
    write(&f.wc.join("d/x.txt"), "x\nedited\n");
    wc.rename("d", "e").await.unwrap();
    let paths: Vec<String> = wc.status().await.unwrap().into_iter().map(|s| s.path).collect();
    assert!(paths.contains(&"e/x.txt".to_string()), "{paths:?}");
    wc.commit(&paths, "rename folder", Auth::default()).await.unwrap();
    assert!(wc.status().await.unwrap().is_empty());
    sh_svn(&f.wc, &["update", "-q"]);
    let x = sh_svn(&f.wc, &["cat", &format!("{}/e/x.txt", f.url)]);
    assert_eq!(x, "x\nedited\n");
}

#[tokio::test]
async fn repairs_a_rename_done_outside_svn() {
    let f = fixture();
    let wc = WorkingCopy::open(svn(), &f.wc).await.unwrap().0;

    fs::rename(f.wc.join("a.txt"), f.wc.join("b.txt")).unwrap();
    write(&f.wc.join("b.txt"), "a\nedited after rename\n");
    let st = wc.status().await.unwrap();
    assert!(st.iter().any(|s| s.path == "a.txt" && s.item == ItemStatus::Missing));

    assert!(wc.repair_move("b.txt", "a.txt").await.is_err(), "arguments the wrong way round");
    wc.repair_move("a.txt", "b.txt").await.unwrap();
    assert_eq!(fs::read_to_string(f.wc.join("b.txt")).unwrap(), "a\nedited after rename\n");
    let st = wc.status().await.unwrap();
    assert!(st.iter().any(|s| s.path == "b.txt" && s.moved_from.as_deref() == Some("a.txt")), "{st:?}");

    wc.commit(&s(&["b.txt"]), "renamed in Finder", Auth::default()).await.unwrap();
    assert!(last_log(&f).contains("/b.txt (from /a.txt:1)"));
}
