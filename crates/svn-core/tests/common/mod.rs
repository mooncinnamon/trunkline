//! Helpers for integration tests that use the real svn binary and throwaway
//! `file://` repositories. Requires `svn` and `svnadmin`.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use svn_core::Svn;

pub fn svn() -> Svn {
    Svn::locate(None).expect("svn must be installed to run integration tests")
}

/// Runs svn synchronously for test setup, panicking on failure.
pub fn sh_svn(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new(svn().path()).args(args).current_dir(cwd).output().unwrap();
    assert!(out.status.success(), "svn {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Creates an empty repository under `dir` and returns its `file://` URL.
pub fn create_repo(dir: &Path) -> String {
    let repo = dir.join("repo");
    let status = Command::new(svn().path().with_file_name("svnadmin"))
        .arg("create")
        .arg(&repo)
        .status()
        .expect("svnadmin must be installed");
    assert!(status.success());
    format!("file://{}", repo.display())
}

pub fn checkout(url: &str, dir: &Path, name: &str) -> PathBuf {
    let wc = dir.join(name);
    sh_svn(dir, &["checkout", "-q", url, wc.to_str().unwrap()]);
    // Canonical path: on macOS the temp dir lives under a /var -> /private/var symlink.
    wc.canonicalize().unwrap()
}

pub fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}
