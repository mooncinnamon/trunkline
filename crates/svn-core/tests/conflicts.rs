//! Conflict details and resolution against throwaway `file://` repositories.
mod common;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use common::*;
use svn_core::{Auth, ConflictKind, ItemStatus, ResolveChoice, SvnError, WorkingCopy};

const BASE: &str = "top\nl2\nl3\nl4\nl5\nl6\nl7\nmid\nl9\nl10\n";

struct Fixture {
    _tmp: tempfile::TempDir,
    url: String,
    wc: PathBuf,
    other: PathBuf,
}

/// r1: `t.txt` (10 lines), `p.txt` (property color=red), `tc.txt`, `b.bin`.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let url = create_repo(tmp.path());
    let wc = checkout(&url, tmp.path(), "wc");
    write(&wc.join("t.txt"), BASE);
    write(&wc.join("p.txt"), "p\n");
    write(&wc.join("tc.txt"), "tree\n");
    fs::write(wc.join("b.bin"), b"\x00\x01base").unwrap();
    sh_svn(&wc, &["add", "-q", "t.txt", "p.txt", "tc.txt", "b.bin"]);
    sh_svn(&wc, &["propset", "-q", "color", "red", "p.txt"]);
    sh_svn(&wc, &["commit", "-q", "-m", "initial"]);
    sh_svn(&wc, &["update", "-q"]);
    let other = checkout(&url, tmp.path(), "other");
    Fixture { _tmp: tmp, url, wc, other }
}

/// Conflicting changes on both sides, then an update: a text conflict with
/// one non-conflicting incoming hunk (line 1), plus property, tree and
/// binary conflicts.
async fn conflicted(f: &Fixture) -> WorkingCopy {
    write(&f.other.join("t.txt"), &BASE.replace("top", "TOP-THEIRS").replace("mid", "mid-theirs"));
    sh_svn(&f.other, &["propset", "-q", "color", "blue", "p.txt"]);
    sh_svn(&f.other, &["rm", "-q", "tc.txt"]);
    fs::write(f.other.join("b.bin"), b"\x00\x02theirs").unwrap();
    sh_svn(&f.other, &["commit", "-q", "-m", "theirs"]);

    write(&f.wc.join("t.txt"), &BASE.replace("mid", "mid-mine"));
    sh_svn(&f.wc, &["propset", "-q", "color", "green", "p.txt"]);
    write(&f.wc.join("tc.txt"), "tree\nedited\n");
    fs::write(f.wc.join("b.bin"), b"\x00\x03mine").unwrap();

    let wc = WorkingCopy::open(svn(), &f.wc).await.unwrap().0;
    let result = wc.update(Auth::default(), &mut |_| {}).await.unwrap();
    assert_eq!(result.conflicts.len(), 4, "{result:?}");
    wc
}

async fn status_map(wc: &WorkingCopy) -> HashMap<String, (ItemStatus, bool)> {
    wc.status().await.unwrap().into_iter().map(|s| (s.path, (s.item, s.tree_conflicted))).collect()
}

#[tokio::test]
async fn describes_each_kind_of_conflict() {
    let f = fixture();
    let wc = conflicted(&f).await;

    let text = wc.conflicts("t.txt").await.unwrap();
    assert_eq!(text.len(), 1);
    assert_eq!(text[0].kind, ConflictKind::Text);
    assert_eq!((text[0].operation.as_str(), text[0].left_revision, text[0].right_revision), ("update", Some(1), Some(2)));
    assert!(text[0].mine_file.as_deref().unwrap().ends_with("t.txt.mine"));
    assert!(text[0].theirs_file.as_deref().unwrap().ends_with("t.txt.r2"));
    assert!(text[0].base_file.as_deref().unwrap().ends_with("t.txt.r1"));

    let prop = wc.conflicts("p.txt").await.unwrap();
    assert_eq!(prop[0].kind, ConflictKind::Property);
    let prej = prop[0].prop_reject_text.as_deref().unwrap();
    assert!(prej.contains("green") && prej.contains("blue"), "{prej}");

    let tree = wc.conflicts("tc.txt").await.unwrap();
    assert_eq!(tree[0].kind, ConflictKind::Tree);
    assert_eq!((tree[0].tree_action.as_deref(), tree[0].tree_reason.as_deref()), (Some("delete"), Some("edit")));
    assert_eq!(tree[0].choices, [ResolveChoice::Working, ResolveChoice::AcceptDeletion, ResolveChoice::FollowMove]);
    assert_eq!(tree[0].victim_kind.as_deref(), Some("file"));
    assert!(tree[0].left_url.as_deref().unwrap().ends_with("/tc.txt@1"), "{:?}", tree[0].left_url);
    assert_eq!(tree[0].incoming_url, None);

    let bin = wc.conflicts("b.bin").await.unwrap();
    assert!(bin[0].binary);
    assert_eq!(bin[0].choices, [ResolveChoice::MineFull, ResolveChoice::TheirsFull]);

    assert!(wc.conflicts("../x").await.is_err());
}

#[tokio::test]
async fn mine_conflict_keeps_incoming_changes_elsewhere_then_commits() {
    let f = fixture();
    let wc = conflicted(&f).await;

    wc.resolve_conflict("t.txt", ResolveChoice::MineConflict, false, Auth::default()).await.unwrap();
    let text = fs::read_to_string(f.wc.join("t.txt")).unwrap();
    assert_eq!(text, BASE.replace("top", "TOP-THEIRS").replace("mid", "mid-mine"));
    assert!(!f.wc.join("t.txt.mine").exists(), "svn removes its scratch files");
    assert!(wc.conflicts("t.txt").await.unwrap().is_empty());

    // The M5 target: a resolved text conflict commits, while other
    // conflicted files do not block it.
    let result = wc.commit(&["t.txt".to_string()], "resolved", Auth::default()).await.unwrap();
    assert_eq!(result.revision, Some(3));
}

#[tokio::test]
async fn full_choices_take_one_whole_side() {
    let f = fixture();
    let wc = conflicted(&f).await;
    wc.resolve_conflict("t.txt", ResolveChoice::MineFull, false, Auth::default()).await.unwrap();
    assert_eq!(fs::read_to_string(f.wc.join("t.txt")).unwrap(), BASE.replace("mid", "mid-mine"));

    wc.resolve_conflict("b.bin", ResolveChoice::TheirsFull, false, Auth::default()).await.unwrap();
    assert_eq!(fs::read(f.wc.join("b.bin")).unwrap(), b"\x00\x02theirs");
    // Binary files reject the per-hunk choices.
    let f2 = fixture();
    let wc2 = conflicted(&f2).await;
    let err = wc2.resolve_conflict("b.bin", ResolveChoice::MineConflict, false, Auth::default()).await.unwrap_err();
    assert!(matches!(err, SvnError::CommandFailed { .. }), "{err:?}");
}

#[tokio::test]
async fn working_is_refused_while_markers_remain_unless_forced() {
    let f = fixture();
    let wc = conflicted(&f).await;

    let err = wc.resolve_conflict("t.txt", ResolveChoice::Working, false, Auth::default()).await.unwrap_err();
    assert!(matches!(err, SvnError::ConflictMarkersRemain { .. }), "{err:?}");
    assert_eq!(wc.conflicts("t.txt").await.unwrap().len(), 1, "still conflicted");

    // After editing the markers away (as a merge tool would), it resolves.
    write(&f.wc.join("t.txt"), "hand merged\n");
    wc.resolve_conflict("t.txt", ResolveChoice::Working, false, Auth::default()).await.unwrap();
    assert_eq!(fs::read_to_string(f.wc.join("t.txt")).unwrap(), "hand merged\n");

    // Forcing keeps the markers as they are.
    let f2 = fixture();
    let wc2 = conflicted(&f2).await;
    wc2.resolve_conflict("t.txt", ResolveChoice::Working, true, Auth::default()).await.unwrap();
    assert!(fs::read_to_string(f2.wc.join("t.txt")).unwrap().contains("<<<<<<< .mine"));
}

#[tokio::test]
async fn property_and_tree_conflicts_resolve_and_status_clears() {
    let f = fixture();
    let wc = conflicted(&f).await;

    wc.resolve_conflict("p.txt", ResolveChoice::TheirsFull, false, Auth::default()).await.unwrap();
    assert_eq!(sh_svn(&f.wc, &["propget", "color", "p.txt"]).trim(), "blue");

    wc.resolve_conflict("tc.txt", ResolveChoice::Working, false, Auth::default()).await.unwrap();
    let status = status_map(&wc).await;
    // Local edit kept: the file is re-added (with history) and commits again.
    assert_eq!(status["tc.txt"], (ItemStatus::Added, false));
    assert!(!status.contains_key("p.txt"), "{status:?}");
    assert!(!status.contains_key("p.txt.prej"));
}

/// The roles svn gives the files of a `svn merge` conflict, which M6 relies on.
#[tokio::test]
async fn merge_conflict_files() {
    let f = fixture();
    sh_svn(&f.wc, &["copy", "-q", &format!("{}/t.txt", f.url), &format!("{}/t-branch.txt", f.url), "-m", "branch"]);
    sh_svn(&f.wc, &["update", "-q"]);
    write(&f.wc.join("t-branch.txt"), &BASE.replace("mid", "mid-branch"));
    sh_svn(&f.wc, &["commit", "-q", "-m", "branch change"]);
    write(&f.wc.join("t.txt"), &BASE.replace("mid", "mid-trunk"));
    sh_svn(&f.wc, &["commit", "-q", "-m", "trunk change"]);
    sh_svn(&f.wc, &["update", "-q"]);
    // Merge the branch's change into t.txt.
    let out = std::process::Command::new(svn().path())
        .args(["merge", "--non-interactive", "--accept", "postpone", "-c", "3"])
        .arg(format!("{}/t-branch.txt", f.url))
        .arg("t.txt")
        .current_dir(&f.wc)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let wc = WorkingCopy::open(svn(), &f.wc).await.unwrap().0;
    let c = wc.conflicts("t.txt").await.unwrap();
    assert_eq!(c[0].kind, ConflictKind::Text);
    assert_eq!(c[0].operation, "merge");
    assert!(c[0].mine_file.as_deref().unwrap().ends_with(".working"), "{c:?}");
    assert!(c[0].theirs_file.as_deref().unwrap().contains("merge-right"), "{c:?}");
    assert!(c[0].base_file.as_deref().unwrap().contains("merge-left"), "{c:?}");

    // Scratch files of a merge conflict are hidden too.
    let status = status_map(&wc).await;
    assert!(status.keys().all(|p| !p.contains(".merge-") && !p.ends_with(".working")), "{status:?}");
}
