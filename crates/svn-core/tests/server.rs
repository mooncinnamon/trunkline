//! Tests against the dev server from `dev/docker-compose.yml`:
//!
//!   docker compose -f dev/docker-compose.yml up -d --build
//!   cargo test -p svn-core --test server -- --ignored
//!
//! Each test uses its own svn config folder, so nothing touches
//! `~/.subversion` or the Keychain.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};

use svn_core::cert::{fetch_server_certificate, trust_server_certificate};
use svn_core::{
    Auth, CertFailure, ChangeAction, CheckoutDepth, CheckoutRequest, Credentials, DiffLineKind, ErrorKind, ItemStatus,
    LogQuery, NodeKind, Svn, WorkingCopy,
};

const SVN_URL: &str = "svn://localhost/demo";
const HTTPS_URL: &str = "https://127.0.0.1:8443/svn/demo";

fn creds(user: &str, password: &str) -> Credentials {
    Credentials { username: user.into(), password: password.into() }
}

fn with(c: &Credentials) -> Auth<'_> {
    Auth { credentials: Some(c), save: false }
}

/// svn using an empty, throwaway config folder (no cached logins or certificates).
fn isolated_svn() -> (Svn, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (common::svn().with_config_dir(dir.path()), dir)
}

/// A fresh folder in the repository for one test: `^/tests/<name>-<n>`.
async fn scratch_dir(svn: &Svn, name: &str) -> String {
    static N: AtomicUsize = AtomicUsize::new(0);
    let url = format!(
        "{SVN_URL}/tests/{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    );
    let dev = creds("dev", "dev");
    svn.run_with(["mkdir", "--parents", "-m", "test scratch", &url], svn_core::RunOptions { cwd: None, auth: with(&dev) })
        .await
        .unwrap();
    url
}

#[tokio::test]
#[ignore = "needs the dev server (dev/docker-compose.yml)"]
async fn svnserve_login_outcomes() {
    let (svn, _cfg) = isolated_svn();

    let err = svn.remote_info(SVN_URL, Auth::default()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AuthRequired, "{err:?}");

    let err = svn.remote_info(SVN_URL, with(&creds("dev", "wrong"))).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AuthRequired, "{err:?}");

    let info = svn.remote_info(&format!("{SVN_URL}/trunk"), with(&creds("dev", "dev"))).await.unwrap();
    assert_eq!(info.repository_root, SVN_URL);
    assert_eq!(info.relative_url, "^/trunk");
    assert!(info.is_dir);

    // Read-only account: reading works, writing is refused as a permission problem.
    svn.remote_info(SVN_URL, with(&creds("reviewer", "reviewer"))).await.unwrap();
    let reviewer = creds("reviewer", "reviewer");
    let err = svn
        .run_with(["mkdir", "-m", "x", &format!("{SVN_URL}/tags/not-allowed")], svn_core::RunOptions { cwd: None, auth: with(&reviewer) })
        .await
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AccessDenied, "{err:?}");
}

#[tokio::test]
#[ignore = "needs the dev server (dev/docker-compose.yml)"]
async fn https_certificate_must_be_trusted_first() {
    let (svn, _cfg) = isolated_svn();
    let dev = creds("dev", "dev");

    let err = svn.remote_info(HTTPS_URL, with(&dev)).await.unwrap_err();
    let ErrorKind::CertificateUntrusted(failures) = err.kind() else { panic!("{err:?}") };
    assert!(failures.contains(&CertFailure::UnknownCa), "{failures:?}");

    let cert = fetch_server_certificate(HTTPS_URL).await.unwrap();
    assert_eq!(cert.realm, "https://127.0.0.1:8443");
    assert!(cert.subject.contains("localhost"), "{cert:?}");
    assert_eq!(cert.sha256_fingerprint.split(':').count(), 32, "{cert:?}");

    // A fingerprint the user never saw is refused.
    assert!(trust_server_certificate(&svn, HTTPS_URL, "00:11", &failures).await.is_err());
    // Trusting fewer failures than the server has does not help.
    trust_server_certificate(&svn, HTTPS_URL, &cert.sha256_fingerprint, &[CertFailure::Expired]).await.unwrap();
    assert!(matches!(svn.remote_info(HTTPS_URL, with(&dev)).await.unwrap_err().kind(), ErrorKind::CertificateUntrusted(_)));

    trust_server_certificate(&svn, HTTPS_URL, &cert.sha256_fingerprint, &failures).await.unwrap();
    let info = svn.remote_info(HTTPS_URL, with(&dev)).await.unwrap();
    assert_eq!(info.repository_root, HTTPS_URL);

    // Once trusted, a missing login is reported as such.
    let err = svn.remote_info(HTTPS_URL, Auth::default()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AuthRequired, "{err:?}");
}

#[tokio::test]
#[ignore = "needs the dev server (dev/docker-compose.yml)"]
async fn checkout_then_commit_with_credentials() {
    let (svn, _cfg) = isolated_svn();
    let dev = creds("dev", "dev");
    let url = scratch_dir(&svn, "checkout").await;
    svn.run_with(["mkdir", "-m", "seed", &format!("{url}/sub")], svn_core::RunOptions { cwd: None, auth: with(&dev) })
        .await
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("wc");
    let mut received = Vec::new();
    let req = CheckoutRequest { url: &url, path: &path, revision: None, depth: CheckoutDepth::Infinity };
    let rev = svn.checkout(&req, with(&dev), &mut |p| received.push(p.to_owned())).await.unwrap();
    assert!(rev.is_some());
    assert!(received.iter().any(|p| p.ends_with("sub")), "{received:?}");

    // Without credentials (and with an empty svn cache) the checkout fails as a login problem.
    let other = tmp.path().canonicalize().unwrap().join("wc2");
    let req2 = CheckoutRequest { url: &url, path: &other, revision: None, depth: CheckoutDepth::Empty };
    let err = svn.checkout(&req2, Auth::default(), &mut |_| {}).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AuthRequired, "{err:?}");

    let (wc, info) = WorkingCopy::open(svn.clone(), &path).await.unwrap();
    assert_eq!(info.url, url);
    common::write(&path.join("sub/new.txt"), "hello\n");
    let err = wc.commit(&["sub/new.txt".to_string()], "no login", Auth::default()).await.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AuthRequired, "{err:?}");
    assert_eq!(wc.status().await.unwrap()[0].item, ItemStatus::Unversioned, "failed commit rolled back the add");

    let result = wc.commit(&["sub/new.txt".to_string()], "with login", with(&dev)).await.unwrap();
    assert!(result.revision.is_some());
    assert!(wc.status().await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "needs the dev server (dev/docker-compose.yml)"]
async fn history_paging_search_and_revision_diffs() {
    let (svn, _cfg) = isolated_svn();
    let dev = creds("dev", "dev");
    let url = scratch_dir(&svn, "history").await;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("wc");
    let req = CheckoutRequest { url: &url, path: &path, revision: None, depth: CheckoutDepth::Infinity };
    svn.checkout(&req, with(&dev), &mut |_| {}).await.unwrap();
    let (wc, _) = WorkingCopy::open(svn.clone(), &path).await.unwrap();

    // Names that need care in URLs: a literal %20, #, a space, Korean.
    let names = ["a%20b.txt", "c#d.txt", "한글 파일.txt"];
    let mut revs = Vec::new();
    for name in names {
        common::write(&path.join(name), &format!("{name}\n"));
        revs.push(wc.commit(&[name.to_string()], &format!("add {name}"), with(&dev)).await.unwrap().revision.unwrap());
    }
    common::write(&path.join("dir/inner.txt"), "inner\n");
    let dir_rev = wc.commit(&["dir".to_string()], "add folder", with(&dev)).await.unwrap().revision.unwrap();
    std::fs::remove_file(path.join("c#d.txt")).unwrap();
    let del_rev = wc.commit(&["c#d.txt".to_string()], "delete c#d", with(&dev)).await.unwrap().revision.unwrap();

    // The working copy is still at its checkout revision; the log must include newer commits.
    let mut all = Vec::new();
    let mut start = None;
    loop {
        let page = wc.log(&LogQuery { start, limit: 2, search: None }, with(&dev)).await.unwrap();
        assert!(page.entries.len() <= 2);
        all.extend(page.entries);
        match page.next_start {
            Some(next) => start = Some(next),
            None => break,
        }
    }
    let got: Vec<u32> = all.iter().map(|e| e.revision).collect();
    assert!(got.windows(2).all(|w| w[0] > w[1]), "newest first, no repeats: {got:?}");
    for r in revs.iter().chain([&dir_rev, &del_rev]) {
        assert!(got.contains(r), "r{r} missing from {got:?}");
    }
    assert_eq!(all[0].revision, del_rev);
    assert_eq!(all[0].author.as_deref(), Some("dev"));

    // Search filters per page but keeps paging exact.
    let page = wc.log(&LogQuery { start: None, limit: 50, search: Some("C#D") }, with(&dev)).await.unwrap();
    let hits: Vec<u32> = page.entries.iter().map(|e| e.revision).collect();
    assert_eq!(hits, [del_rev, revs[1]]);
    assert!(page.scanned as usize > hits.len());

    let entry = |rev: u32| all.iter().find(|e| e.revision == rev).unwrap();
    let repo_root = "svn://localhost/demo";
    for (name, rev) in names.iter().zip(&revs) {
        let change = &entry(*rev).changed_paths[0];
        assert_eq!(change.action, ChangeAction::Added);
        let diff = svn.revision_diff(repo_root, &change.path, *rev, change, with(&dev)).await.unwrap();
        let lines = &diff.hunks.first().unwrap_or_else(|| panic!("no diff for {name}")).lines;
        assert_eq!((lines[0].kind, lines[0].text.as_str()), (DiffLineKind::Added, *name));
    }

    let deleted = &entry(del_rev).changed_paths[0];
    let diff = svn.revision_diff(repo_root, &deleted.path, del_rev, deleted, with(&dev)).await.unwrap();
    assert_eq!(diff.hunks[0].lines[0].kind, DiffLineKind::Removed);

    let folder = entry(dir_rev).changed_paths.iter().find(|c| c.kind == NodeKind::Dir).unwrap();
    let diff = svn.revision_diff(repo_root, &folder.path, dir_rev, folder, with(&dev)).await.unwrap();
    assert!(diff.hunks.is_empty(), "folders are not diffed");
}

/// M6 against the real server: a project folder with trunk/branches/tags,
/// a Korean-named branch, and trunk ↔ branch merges round and round, all
/// through the library calls the app uses.
#[tokio::test]
#[ignore = "needs the dev server (dev/docker-compose.yml)"]
async fn branch_round_trip_on_server() {
    let (svn, _cfg) = isolated_svn();
    let dev = creds("dev", "dev");
    let project = scratch_dir(&svn, "branches").await;
    let (trunk, branches, tags) = (format!("{project}/trunk"), format!("{project}/branches"), format!("{project}/tags"));
    svn.run_with(["mkdir", "-m", "layout", &trunk, &branches, &tags], svn_core::RunOptions { cwd: None, auth: with(&dev) })
        .await
        .unwrap();

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().canonicalize().unwrap().join("wc");
    let req = CheckoutRequest { url: &trunk, path: &path, revision: None, depth: CheckoutDepth::Infinity };
    svn.checkout(&req, with(&dev), &mut |_| {}).await.unwrap();
    let (wc, info) = WorkingCopy::open(svn.clone(), &path).await.unwrap();
    common::write(&path.join("a.txt"), "one\ntwo\nthree\n");
    wc.commit(&["a.txt".to_string()], "add a", with(&dev)).await.unwrap();

    // Create the branch the way the app does: from the detected layout.
    let layout = svn_core::detect_layout(&info.relative_url).unwrap();
    assert!(layout.project.starts_with("tests/branches-"), "{layout:?}");
    let branch = svn_core::repo_url(&info.repository_root, &layout.item_path(svn_core::BranchKind::Branch, "왕복 브랜치"));
    svn.create_copy(&trunk, None, &branch, "브랜치 생성", with(&dev)).await.unwrap();
    let list = svn.list_branches(&info.repository_root, &info.relative_url, with(&dev)).await.unwrap();
    let names: Vec<_> = list.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["trunk", "왕복 브랜치"]);
    let branch = list.items[1].url.clone();

    let commit_all = |msg: &'static str| {
        let wc = &wc;
        let dev = &dev;
        async move {
            let paths: Vec<String> = wc.status().await.unwrap().into_iter().map(|s| s.path).collect();
            wc.commit(&paths, msg, with(dev)).await.unwrap().revision.unwrap()
        }
    };

    // branch work → merge into trunk
    wc.switch(&branch, with(&dev), &mut |_| {}).await.unwrap();
    common::write(&path.join("a.txt"), "one\ntwo\nthree\nbranch\n");
    common::write(&path.join("b.txt"), "b\n");
    wc.add(&["b.txt".to_string()]).await.unwrap();
    commit_all("branch work").await;
    wc.switch(&trunk, with(&dev), &mut |_| {}).await.unwrap();
    let r = wc.merge(&branch, None, with(&dev), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty() && r.changed == 2, "{r:?}");
    commit_all("merge branch into trunk").await;

    // trunk work → sync into branch
    common::write(&path.join("a.txt"), "ONE\ntwo\nthree\nbranch\n");
    commit_all("trunk work").await;
    wc.switch(&branch, with(&dev), &mut |_| {}).await.unwrap();
    let r = wc.merge(&trunk, None, with(&dev), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty() && r.changed == 1, "{r:?}");
    commit_all("sync trunk into branch").await;

    // more branch work → merge back again
    common::write(&path.join("b.txt"), "b\nb2\n");
    commit_all("branch work 2").await;
    wc.switch(&trunk, with(&dev), &mut |_| {}).await.unwrap();
    let r = wc.merge(&branch, None, with(&dev), &mut |_| {}).await.unwrap();
    assert!(r.merged && r.conflicts.is_empty() && r.changed == 1, "{r:?}");
    commit_all("merge branch into trunk again").await;

    assert_eq!(std::fs::read_to_string(path.join("a.txt")).unwrap(), "ONE\ntwo\nthree\nbranch\n");
    assert_eq!(std::fs::read_to_string(path.join("b.txt")).unwrap(), "b\nb2\n");
    wc.update(with(&dev), &mut |_| {}).await.unwrap();
    assert!(wc.eligible_revisions(&branch, with(&dev)).await.unwrap().is_empty(), "nothing left to merge back");
}
