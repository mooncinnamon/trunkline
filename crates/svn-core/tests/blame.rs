//! Blame of working-copy files and of files at a revision.
mod common;

use common::*;
use svn_core::{Auth, WorkingCopy};

#[tokio::test]
async fn blames_working_files_and_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let url = create_repo(tmp.path());
    let wc_path = checkout(&url, tmp.path(), "wc");
    write(&wc_path.join("a b@.txt"), "one\ntwo\n");
    write(&wc_path.join("bin.dat"), "x\0y");
    sh_svn(&wc_path, &["add", "-q", "a b@.txt@", "bin.dat"]);
    sh_svn(&wc_path, &["commit", "-q", "-m", "r1"]);
    write(&wc_path.join("a b@.txt"), "one\nTWO\nthree");
    sh_svn(&wc_path, &["commit", "-q", "-m", "r2"]);
    write(&wc_path.join("a b@.txt"), "one\nTWO\nthree\n로컬\n");

    let wc = WorkingCopy::open(svn(), &wc_path).await.unwrap().0;
    let b = wc.blame("a b@.txt", Auth::default()).await.unwrap();
    assert!(!b.out_of_date && !b.binary, "{b:?}");
    let got: Vec<_> = b.lines.iter().map(|l| (l.revision, l.text.as_str())).collect();
    assert_eq!(got, [(Some(1), "one"), (Some(2), "TWO"), (None, "three"), (None, "로컬")]);
    assert!(b.lines[0].author.is_some() && b.lines[0].date.is_some());

    assert!(wc.blame("bin.dat", Auth::default()).await.unwrap().binary);

    let at1 = wc.svn().blame_at(&url, "/a b@.txt", 1, Auth::default()).await.unwrap();
    let got: Vec<_> = at1.lines.iter().map(|l| (l.revision, l.text.as_str())).collect();
    assert_eq!(got, [(Some(1), "one"), (Some(1), "two")]);
    assert_eq!(at1.path, "a b@.txt");
}
