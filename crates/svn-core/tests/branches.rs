//! Branches, switch and merge against a throwaway `file://` repository,
//! using only the library's own calls (as the app does: no `svn update`
//! between a commit and the next merge).
mod common;

use std::fs;
use std::path::PathBuf;

use common::*;
use svn_core::{Auth, BranchKind, ItemStatus, SvnError, WorkingCopy, detect_layout, repo_url};

struct Fixture {
    _tmp: tempfile::TempDir,
    root_url: String,
    wc: PathBuf,
}

/// r1: trunk/branches/tags, r2: trunk/a.txt. The working copy is on trunk.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root_url = create_repo(tmp.path());
    sh_svn(
        tmp.path(),
        &["mkdir", "-q", "-m", "layout", &format!("{root_url}/trunk"), &format!("{root_url}/branches"), &format!("{root_url}/tags")],
    );
    let wc = checkout(&format!("{root_url}/trunk"), tmp.path(), "wc");
    write(&wc.join("a.txt"), "one\ntwo\nthree\n");
    sh_svn(&wc, &["add", "-q", "a.txt"]);
    sh_svn(&wc, &["commit", "-q", "-m", "add a"]);
    Fixture { _tmp: tmp, root_url, wc }
}

async fn open(f: &Fixture) -> WorkingCopy {
    WorkingCopy::open(svn(), &f.wc).await.unwrap().0
}

/// Commits every change, the root's merge info included.
async fn commit_all(wc: &WorkingCopy, message: &str) -> u32 {
    let paths: Vec<String> = wc.status().await.unwrap().into_iter().map(|s| s.path).collect();
    assert!(!paths.is_empty(), "nothing to commit for {message}");
    wc.commit(&paths, message, Auth::default()).await.unwrap().revision.unwrap()
}

async fn relative_url(wc: &WorkingCopy) -> String {
    wc.info().await.unwrap().relative_url
}

#[tokio::test]
async fn lists_and_creates_branches_and_tags() {
    let f = fixture();
    let svn = svn();
    let trunk = format!("{}/trunk", f.root_url);

    let rev = svn.create_copy(&trunk, None, &repo_url(&f.root_url, "branches/새 기능"), "브랜치 생성", Auth::default()).await.unwrap();
    assert_eq!(rev, Some(3));
    svn.create_copy(&trunk, Some(2), &repo_url(&f.root_url, "tags/v1.0"), "tag", Auth::default()).await.unwrap();

    // Copying onto an existing name would nest a copy inside it; refused.
    let err = svn.create_copy(&trunk, None, &repo_url(&f.root_url, "branches/새 기능"), "again", Auth::default()).await.unwrap_err();
    assert!(matches!(err, SvnError::AlreadyExists { .. }), "{err:?}");

    let list = svn.list_branches(&f.root_url, "^/trunk", Auth::default()).await.unwrap();
    let layout = list.layout.unwrap();
    assert_eq!((layout.kind, layout.project.as_str()), (BranchKind::Trunk, ""));
    let names: Vec<_> = list.items.iter().map(|i| (i.kind, i.name.as_str())).collect();
    assert_eq!(names, [(BranchKind::Trunk, "trunk"), (BranchKind::Branch, "새 기능"), (BranchKind::Tag, "v1.0")]);
    assert_eq!(list.items[1].revision, Some(3));
    assert!(list.items[1].url.ends_with("/branches/새%20기능"), "{}", list.items[1].url);

    // Outside the standard layout: no list, no error.
    let none = svn.list_branches(&f.root_url, "^/", Auth::default()).await.unwrap();
    assert!(none.layout.is_none() && none.items.is_empty());

    // Switch to the branch with a space and Korean in its name.
    let wc = open(&f).await;
    wc.switch(&list.items[1].url, Auth::default(), &mut |_| {}).await.unwrap();
    let rel = relative_url(&wc).await;
    assert_eq!(detect_layout(&rel).unwrap().name, "새 기능", "{rel}");

    // Delete a tag with a space and Korean in its name (by its listed,
    // escaped URL); it can be copied back from the revision before.
    let tag_url = repo_url(&f.root_url, "tags/릴리스 1");
    svn.create_copy(&trunk, None, &tag_url, "tag", Auth::default()).await.unwrap();
    let listed = svn.list_branches(&f.root_url, "^/trunk", Auth::default()).await.unwrap();
    let tag = listed.items.iter().find(|i| i.name == "릴리스 1").unwrap();
    let deleted = svn.delete_url(&tag.url, "태그 삭제", Auth::default()).await.unwrap().unwrap();
    let after = svn.list_branches(&f.root_url, "^/trunk", Auth::default()).await.unwrap();
    assert!(after.items.iter().all(|i| i.name != "릴리스 1"), "{:?}", after.items);
    svn.create_copy(&tag_url, Some(deleted - 1), &tag_url, "restore", Auth::default()).await.unwrap();
    let restored = svn.list_branches(&f.root_url, "^/trunk", Auth::default()).await.unwrap();
    assert!(restored.items.iter().any(|i| i.name == "릴리스 1"));
}

/// The M6 target: trunk → branch → trunk merges, round and round.
#[tokio::test]
async fn round_trip_merges_between_trunk_and_branch() {
    let f = fixture();
    let svn = svn();
    let trunk = format!("{}/trunk", f.root_url);
    let branch = format!("{}/branches/feat", f.root_url);
    svn.create_copy(&trunk, None, &branch, "branch", Auth::default()).await.unwrap();
    let wc = open(&f).await;

    // 1. Work on the branch.
    wc.switch(&branch, Auth::default(), &mut |_| {}).await.unwrap();
    write(&f.wc.join("a.txt"), "one\ntwo\nthree\nbranch line\n");
    write(&f.wc.join("b.txt"), "new on branch\n");
    wc.add(&["b.txt".to_string()]).await.unwrap();
    commit_all(&wc, "branch work").await;

    // 2. Merge the branch into trunk, right after the commit above (a
    //    mixed-revision working copy, which merge updates first).
    wc.switch(&trunk, Auth::default(), &mut |_| {}).await.unwrap();
    assert!(!wc.eligible_revisions(&branch, Auth::default()).await.unwrap().is_empty());
    let r = wc.merge(&branch, None, Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty() && !r.interrupted, "{r:?}");
    let status: Vec<_> = wc.status().await.unwrap().into_iter().map(|s| s.path).collect();
    assert!(status.contains(&".".to_string()), "merge info is recorded on the root: {status:?}");
    // The root's property change can be diffed on its own.
    let root_diff = wc.diff(".").await.unwrap();
    assert!(root_diff.has_property_changes && root_diff.hunks.is_empty(), "{root_diff:?}");
    commit_all(&wc, "merge feat into trunk").await;
    assert_eq!(fs::read_to_string(f.wc.join("b.txt")).unwrap(), "new on branch\n");

    // 3. More work on trunk, then sync trunk into the branch.
    write(&f.wc.join("a.txt"), "ONE\ntwo\nthree\nbranch line\n");
    commit_all(&wc, "trunk work").await;
    wc.switch(&branch, Auth::default(), &mut |_| {}).await.unwrap();
    let r = wc.merge(&trunk, None, Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty(), "{r:?}");
    commit_all(&wc, "sync trunk into feat").await;
    assert!(fs::read_to_string(f.wc.join("a.txt")).unwrap().starts_with("ONE"));

    // 4. More branch work, then merge back into trunk again.
    write(&f.wc.join("b.txt"), "new on branch\nsecond round\n");
    commit_all(&wc, "branch work 2").await;
    wc.switch(&trunk, Auth::default(), &mut |_| {}).await.unwrap();
    let r = wc.merge(&branch, None, Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty(), "{r:?}");
    commit_all(&wc, "merge feat into trunk again").await;
    assert_eq!(fs::read_to_string(f.wc.join("b.txt")).unwrap(), "new on branch\nsecond round\n");

    // Nothing left to merge either way.
    let up = wc.update(Auth::default(), &mut |_| {}).await.unwrap();
    assert!(up.conflicts.is_empty());
    assert_eq!(wc.eligible_revisions(&branch, Auth::default()).await.unwrap(), Vec::<u32>::new());
    wc.switch(&branch, Auth::default(), &mut |_| {}).await.unwrap();
    // Trunk's own merge commit (the last one) is listed as not yet merged
    // into the branch, but merging it brings no content changes.
    assert_eq!(wc.eligible_revisions(&trunk, Auth::default()).await.unwrap().len(), 1);
    let r = wc.merge(&trunk, None, Auth::default(), &mut |_| {}).await.unwrap();
    assert_eq!(r.changed, 0, "{r:?}");
}

#[tokio::test]
async fn merge_refuses_local_changes_and_reports_conflicts() {
    let f = fixture();
    let svn = svn();
    let trunk = format!("{}/trunk", f.root_url);
    let branch = format!("{}/branches/feat", f.root_url);
    svn.create_copy(&trunk, None, &branch, "branch", Auth::default()).await.unwrap();
    let wc = open(&f).await;

    write(&f.wc.join("a.txt"), "local edit\n");
    let err = wc.merge(&branch, None, Auth::default(), &mut |_| {}).await.unwrap_err();
    assert!(matches!(err, SvnError::LocalChanges { count: 1 }), "{err:?}");
    // Also when the change sits in a changelist (svn lists it separately).
    wc.set_changelist(&["a.txt".to_string()], Some("later")).await.unwrap();
    let err = wc.merge(&branch, None, Auth::default(), &mut |_| {}).await.unwrap_err();
    assert!(matches!(err, SvnError::LocalChanges { count: 1 }), "{err:?}");
    commit_all(&wc, "trunk edit").await;

    wc.switch(&branch, Auth::default(), &mut |_| {}).await.unwrap();
    write(&f.wc.join("a.txt"), "branch edit\n");
    let edit_rev = commit_all(&wc, "branch edit").await;
    write(&f.wc.join("b.txt"), "later\n");
    wc.add(&["b.txt".to_string()]).await.unwrap();
    let later_rev = commit_all(&wc, "branch adds b.txt").await;
    wc.switch(&trunk, Auth::default(), &mut |_| {}).await.unwrap();

    let r = wc.merge(&branch, None, Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged);
    assert_eq!(r.conflicts, ["a.txt"]);
    let status: Vec<_> = wc.status().await.unwrap().into_iter().map(|s| (s.path, s.item)).collect();
    assert!(status.contains(&("a.txt".to_string(), ItemStatus::Conflicted)), "{status:?}");
    assert!(status.iter().all(|(p, _)| !p.contains(".merge-")), "scratch files hidden: {status:?}");

    // Backing out of the merge: revert everything, root included.
    let paths: Vec<String> = status.into_iter().map(|(p, _)| p).collect();
    wc.revert(&paths).await.unwrap();
    assert!(wc.status().await.unwrap().is_empty());

    // Picking both revisions: svn stops after the conflicting one, and the
    // result says which revisions it did merge.
    let r = wc.merge(&branch, Some(&[later_rev, edit_rev]), Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.interrupted, "{r:?}");
    assert_eq!(r.applied, [format!("r{edit_rev}")], "{r:?}");
    assert!(!f.wc.join("b.txt").exists(), "the later revision was not merged");
}

/// dev → trunk by picking revisions, with dev's own "sync trunk" merge
/// marked; the merged revisions in History; undoing a revision from before
/// the branch was made.
#[tokio::test]
async fn cherry_pick_history_and_reverting_a_revision() {
    let f = fixture();
    let svn = svn();
    let trunk = format!("{}/trunk", f.root_url);
    let dev = format!("{}/branches/dev", f.root_url);
    let wc = open(&f).await;
    write(&f.wc.join("z.txt"), "z\n");
    wc.add(&["z.txt".to_string()]).await.unwrap();
    let z_rev = commit_all(&wc, "trunk adds z.txt").await; // before the branch
    svn.create_copy(&trunk, None, &dev, "branch", Auth::default()).await.unwrap();

    wc.switch(&dev, Auth::default(), &mut |_| {}).await.unwrap();
    let mut dev_revs = Vec::new();
    for (i, name) in ["b.txt", "c.txt", "e.txt"].iter().enumerate() {
        write(&f.wc.join(name), &format!("dev {i}\n"));
        wc.add(&[name.to_string()]).await.unwrap();
        dev_revs.push(commit_all(&wc, &format!("dev adds {name}")).await);
    }
    let [b_rev, c_rev, e_rev] = dev_revs[..] else { unreachable!() };
    wc.switch(&trunk, Auth::default(), &mut |_| {}).await.unwrap();
    write(&f.wc.join("a.txt"), "one\ntwo\nthree\ntrunk\n");
    let trunk_rev = commit_all(&wc, "trunk work").await;
    wc.switch(&dev, Auth::default(), &mut |_| {}).await.unwrap();
    wc.merge(&trunk, None, Auth::default(), &mut |_| {}).await.unwrap();
    let sync_rev = commit_all(&wc, "sync trunk into dev").await;

    // Candidates for dev → trunk, with their log; the sync merge is marked.
    wc.switch(&trunk, Auth::default(), &mut |_| {}).await.unwrap();
    let cands = wc.merge_candidates(&dev, Auth::default()).await.unwrap();
    let revs: Vec<(u32, bool)> = cands.iter().map(|c| (c.entry.revision, c.sync)).collect();
    for r in [b_rev, c_rev, e_rev] {
        assert!(revs.contains(&(r, false)), "{revs:?}");
    }
    assert!(revs.contains(&(sync_rev, true)), "{revs:?}");
    assert_eq!(cands.iter().find(|c| c.entry.revision == c_rev).unwrap().entry.message, "dev adds c.txt");

    // Pick e and b (two separate ranges, given out of order): both counted.
    let r = wc.merge(&dev, Some(&[e_rev, b_rev]), Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty(), "{r:?}");
    assert_eq!(r.changed, 2, "{r:?}");
    assert_eq!(r.applied, [format!("r{b_rev}"), format!("r{e_rev}")], "{r:?}");
    let status: Vec<String> = wc.status().await.unwrap().into_iter().map(|s| s.path).collect();
    assert!(status.contains(&"b.txt".into()) && status.contains(&"e.txt".into()) && !status.contains(&"c.txt".into()), "{status:?}");
    let picked = commit_all(&wc, "pick r4 r6").await;
    let left: Vec<u32> = wc.merge_candidates(&dev, Auth::default()).await.unwrap().iter().map(|c| c.entry.revision).collect();
    assert!(left.contains(&c_rev) && !left.contains(&b_rev) && !left.contains(&e_rev), "{left:?}");

    // History shows what the commit merged.
    let merged: Vec<u32> = wc.merged_revisions(picked, Auth::default()).await.unwrap().iter().map(|e| e.revision).collect();
    assert_eq!(merged, [e_rev, b_rev]);
    assert!(wc.merged_revisions(trunk_rev, Auth::default()).await.unwrap().is_empty());

    // On the branch, undo the trunk revision from before the branch existed.
    wc.switch(&dev, Auth::default(), &mut |_| {}).await.unwrap();
    let r = wc.revert_revision(z_rev, Auth::default(), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty() && r.changed == 1, "{r:?}");
    let st: Vec<_> = wc.status().await.unwrap().into_iter().map(|s| (s.path, s.item)).collect();
    assert!(st.contains(&("z.txt".to_string(), ItemStatus::Deleted)), "{st:?}");
}
