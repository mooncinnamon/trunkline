//! Integration tests against the real svn binary and a throwaway `file://`
//! repository. Requires `svn` and `svnadmin` to be installed.

mod common;

use std::ffi::OsStr;

use common::{create_repo, svn};
use svn_core::SvnError;

#[tokio::test]
async fn reports_supported_version() {
    let version = svn().version().await.unwrap();
    assert!(version.is_supported(), "svn {version} is older than the minimum");
}

#[tokio::test]
async fn checkout_and_info_on_local_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let url = create_repo(tmp.path());
    let wc = tmp.path().join("wc");

    svn().run([OsStr::new("checkout"), OsStr::new(&url), wc.as_os_str()]).await.unwrap();

    let info = svn().run([OsStr::new("info"), OsStr::new("--xml"), wc.as_os_str()]).await.unwrap();
    assert!(info.stdout.contains("<url>") && info.stdout.contains(&url));
}

#[tokio::test]
async fn non_working_copy_yields_error_code() {
    let tmp = tempfile::tempdir().unwrap();
    let err = svn().run([OsStr::new("info"), tmp.path().as_os_str()]).await.unwrap_err();
    assert!(err.has_code("E155007"), "unexpected error: {err:?}");
    assert!(matches!(err, SvnError::CommandFailed { .. }));
}
