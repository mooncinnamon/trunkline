//! Tree conflicts after merge and update, and the ways to resolve them,
//! against throwaway `file://` repositories. Setup uses the svn command
//! line; the operations under test use the library, as the app does.
mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use svn_core::{Auth, ConflictKind, ItemStatus, ResolveChoice, WorkingCopy};

fn ci(wc: &Path, message: &str) {
    sh_svn(wc, &["commit", "-q", "-m", message]);
}

async fn open(wc: &Path) -> WorkingCopy {
    WorkingCopy::open(svn(), wc).await.unwrap().0
}

async fn status(wc: &WorkingCopy) -> Vec<(String, ItemStatus, bool)> {
    wc.status().await.unwrap().into_iter().map(|s| (s.path, s.item, s.tree_conflicted)).collect()
}

async fn tree_choices(wc: &WorkingCopy, path: &str) -> Vec<ResolveChoice> {
    let c = wc.conflicts(path).await.unwrap();
    c.into_iter().find(|c| c.kind == ConflictKind::Tree).unwrap_or_else(|| panic!("{path}: no tree conflict")).choices
}

/// trunk and branches/dev from a common base; the working copy is on trunk
/// with trunk's own changes committed, ready to merge dev.
///
/// - a.txt: renamed to b.txt (and edited) on dev, edited on trunk
/// - d.txt and folder dd: deleted on dev, edited on trunk
/// - q.txt: edited on dev, deleted on trunk
/// - c.bin: added on both, dev's is not UTF-8
struct MergeFixture {
    _tmp: tempfile::TempDir,
    wc: PathBuf,
    dev: String,
    dev_c: Vec<u8>,
}

fn merge_fixture() -> MergeFixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = create_repo(tmp.path());
    let (trunk, dev) = (format!("{root}/trunk"), format!("{root}/branches/dev"));
    sh_svn(tmp.path(), &["mkdir", "-q", "-m", "layout", &trunk, &format!("{root}/branches")]);
    let wc = checkout(&trunk, tmp.path(), "wc");
    write(&wc.join("a.txt"), "1\n2\n3\n4\n5\n");
    write(&wc.join("d.txt"), "x\n");
    write(&wc.join("q.txt"), "q\n");
    fs::create_dir(wc.join("dd")).unwrap();
    write(&wc.join("dd/f.txt"), "in\n");
    sh_svn(&wc, &["add", "-q", "a.txt", "d.txt", "q.txt", "dd"]);
    ci(&wc, "base");
    sh_svn(&wc, &["copy", "-q", "-m", "branch", &trunk, &dev]);

    sh_svn(&wc, &["switch", "-q", &dev]);
    sh_svn(&wc, &["move", "-q", "a.txt", "b.txt"]);
    write(&wc.join("b.txt"), "1\n2\n3\n4\n5\ndev\n");
    sh_svn(&wc, &["delete", "-q", "d.txt", "dd"]);
    write(&wc.join("q.txt"), "q dev\n");
    let dev_c = b"\xb0\xa1 dev \xff\x00\n".to_vec();
    fs::write(wc.join("c.bin"), &dev_c).unwrap();
    sh_svn(&wc, &["add", "-q", "c.bin"]);
    ci(&wc, "dev");

    sh_svn(&wc, &["switch", "-q", &trunk]);
    write(&wc.join("a.txt"), "trunk\n2\n3\n4\n5\n");
    write(&wc.join("d.txt"), "x\ntrunk\n");
    write(&wc.join("dd/f.txt"), "in trunk\n");
    sh_svn(&wc, &["delete", "-q", "q.txt"]);
    write(&wc.join("c.bin"), "trunk c\n");
    sh_svn(&wc, &["add", "-q", "c.bin"]);
    ci(&wc, "trunk");
    MergeFixture { _tmp: tmp, wc, dev, dev_c }
}

#[tokio::test]
async fn merge_follows_renames_and_offers_choices_for_the_rest() {
    let f = merge_fixture();
    let wc = open(&f.wc).await;
    let r = wc.merge(&f.dev, None, Auth::default(), &mut |_| {}).await.unwrap();

    // The rename was followed: both edits are in b.txt, nothing to decide.
    assert_eq!(r.moves_followed, ["a.txt"], "{r:?}");
    assert!(!r.conflicts.contains(&"a.txt".to_string()), "{r:?}");
    assert_eq!(fs::read_to_string(f.wc.join("b.txt")).unwrap(), "trunk\n2\n3\n4\n5\ndev\n");
    let mut left = r.conflicts.clone();
    left.sort();
    assert_eq!(left, ["c.bin", "d.txt", "dd", "q.txt"], "{r:?}");

    use ResolveChoice::*;
    assert_eq!(tree_choices(&wc, "d.txt").await, [Working, AcceptDeletion, FollowMove]);
    assert_eq!(tree_choices(&wc, "dd").await, [Working, AcceptDeletion, FollowMove]);
    assert_eq!(tree_choices(&wc, "q.txt").await, [Working, FollowMove]);
    assert_eq!(tree_choices(&wc, "c.bin").await, [Working, TheirsFull]);

    // A real deletion: following finds no rename and leaves the conflict.
    assert!(!wc.resolve_conflict("d.txt", FollowMove, false, Auth::default()).await.unwrap());
    assert!(wc.resolve_conflict("d.txt", AcceptDeletion, false, Auth::default()).await.unwrap());
    assert!(wc.resolve_conflict("dd", AcceptDeletion, false, Auth::default()).await.unwrap());

    // Edited there, deleted here: the incoming change can be shown.
    let diff = wc.incoming_diff("q.txt", Auth::default()).await.unwrap();
    let text: Vec<String> = diff.hunks.iter().flat_map(|h| h.lines.iter().map(|l| l.text.clone())).collect();
    assert!(text.contains(&"q dev".to_string()), "{diff:?}");
    assert!(wc.resolve_conflict("q.txt", Working, false, Auth::default()).await.unwrap());

    // Both added: the incoming file replaces mine byte for byte.
    assert!(wc.resolve_conflict("c.bin", TheirsFull, false, Auth::default()).await.unwrap());
    assert_eq!(fs::read(f.wc.join("c.bin")).unwrap(), f.dev_c);

    let st = status(&wc).await;
    assert!(st.iter().all(|(_, _, tc)| !tc), "{st:?}");
    for (p, item) in [("d.txt", ItemStatus::Deleted), ("dd", ItemStatus::Deleted), ("c.bin", ItemStatus::Modified)] {
        assert!(st.iter().any(|(sp, si, _)| sp == p && *si == item), "{p}: {st:?}");
    }
    let paths: Vec<String> = st.into_iter().map(|(p, _, _)| p).collect();
    wc.commit(&paths, "merge dev", Auth::default()).await.unwrap();
}

/// Two working copies of trunk; the other one renames, deletes and edits
/// while this one has local changes, then this one updates.
#[tokio::test]
async fn update_follows_renames_and_resolves_moved_and_deleted_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = create_repo(tmp.path());
    let trunk = format!("{root}/trunk");
    sh_svn(tmp.path(), &["mkdir", "-q", "-m", "trunk", &trunk]);
    let mine = checkout(&trunk, tmp.path(), "mine");
    write(&mine.join("a.txt"), "1\n2\n3\n");
    write(&mine.join("k.txt"), "k\n");
    write(&mine.join("z.txt"), "z\n");
    fs::create_dir(mine.join("zd")).unwrap();
    write(&mine.join("zd/g.txt"), "zd\n");
    sh_svn(&mine, &["add", "-q", "a.txt", "k.txt", "z.txt", "zd"]);
    ci(&mine, "base");

    let other = checkout(&trunk, tmp.path(), "other");
    sh_svn(&other, &["move", "-q", "a.txt", "b.txt"]);
    write(&other.join("k.txt"), "k\nother\n");
    sh_svn(&other, &["delete", "-q", "z.txt", "zd"]);
    ci(&other, "other");

    write(&mine.join("a.txt"), "mine\n2\n3\n");
    sh_svn(&mine, &["move", "-q", "k.txt", "k2.txt"]);
    write(&mine.join("z.txt"), "z mine\n");
    write(&mine.join("zd/g.txt"), "zd mine\n");

    let wc = open(&mine).await;
    let r = wc.update(Auth::default(), &mut |_| {}).await.unwrap();
    assert_eq!(r.moves_followed, ["a.txt"], "{r:?}");
    assert_eq!(fs::read_to_string(mine.join("b.txt")).unwrap(), "mine\n2\n3\n");
    let mut left = r.conflicts.clone();
    left.sort();
    assert_eq!(left, ["k.txt", "z.txt", "zd"], "{r:?}");

    // I moved k.txt away: the incoming edit goes to k2.txt.
    assert_eq!(tree_choices(&wc, "k.txt").await[0], ResolveChoice::MineConflict);
    assert!(wc.resolve_conflict("k.txt", ResolveChoice::MineConflict, false, Auth::default()).await.unwrap());
    assert_eq!(fs::read_to_string(mine.join("k2.txt")).unwrap(), "k\nother\n");

    // Deleted on the server, edited here: accepting the deletion leaves
    // nothing behind (the server already deleted them).
    assert!(wc.resolve_conflict("z.txt", ResolveChoice::AcceptDeletion, false, Auth::default()).await.unwrap());
    assert!(wc.resolve_conflict("zd", ResolveChoice::AcceptDeletion, false, Auth::default()).await.unwrap());
    let st = status(&wc).await;
    assert!(st.iter().all(|(p, _, tc)| !tc && p != "z.txt" && p != "zd" && !p.starts_with("zd/")), "{st:?}");
    assert!(!mine.join("z.txt").exists() && !mine.join("zd").exists());
}
