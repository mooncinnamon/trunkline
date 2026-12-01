//! Operations on a repository URL rather than a working copy.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::parse::info::parse_remote_info;
use crate::{Auth, RunOptions, Svn, SvnError};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RemoteInfo {
    pub url: String,
    pub repository_root: String,
    /// URL relative to the repository root, e.g. `^/trunk`.
    pub relative_url: String,
    /// Latest revision of the repository.
    pub revision: u32,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum CheckoutDepth {
    #[default]
    Infinity,
    Immediates,
    Files,
    Empty,
}

impl CheckoutDepth {
    fn as_arg(self) -> &'static str {
        match self {
            CheckoutDepth::Infinity => "infinity",
            CheckoutDepth::Immediates => "immediates",
            CheckoutDepth::Files => "files",
            CheckoutDepth::Empty => "empty",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CheckoutRequest<'a> {
    pub url: &'a str,
    /// Folder to create; it must not exist yet, or be empty.
    pub path: &'a Path,
    /// `None` checks out the latest revision.
    pub revision: Option<u32>,
    pub depth: CheckoutDepth,
}

impl Svn {
    /// Looks up `url` on the server. Used to validate a URL (and its login)
    /// before a long-running checkout.
    pub async fn remote_info(&self, url: &str, auth: Auth<'_>) -> Result<RemoteInfo, SvnError> {
        let target = peg_url(url);
        let out = self.run_with(["info", "--xml", "--depth", "empty", "--", &target], RunOptions { cwd: None, auth }).await?;
        parse_remote_info(&out.stdout)
    }

    /// Checks out a working copy, calling `on_path` for each path received.
    /// Returns the checked-out revision.
    pub async fn checkout(
        &self,
        req: &CheckoutRequest<'_>,
        auth: Auth<'_>,
        on_path: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Option<u32>, SvnError> {
        validate_checkout_target(req.path)?;
        let target = peg_url(req.url);
        let revision = req.revision.map(|r| r.to_string());
        let mut args = vec!["checkout", "--depth", req.depth.as_arg()];
        if let Some(rev) = &revision {
            args.extend(["--revision", rev]);
        }
        let path = req.path.to_str().ok_or(SvnError::InvalidPath {
            path: req.path.display().to_string(),
            reason: "path is not valid UTF-8",
        })?;
        args.extend(["--", &target, path]);

        let out = self
            .run_with_progress(&args, RunOptions { cwd: None, auth }, &mut |line| {
                // `A    path`, `U    path`, … — status columns, then the path.
                if let Some(p) = line.get(5..).filter(|_| line.as_bytes().get(4) == Some(&b' ')) {
                    on_path(p.trim_start());
                }
            })
            .await?;
        Ok(out.stdout.lines().find_map(|l| l.strip_prefix("Checked out revision ")).and_then(|r| r.trim_end_matches('.').parse().ok()))
    }
}

/// `svn checkout` would happily merge into a non-empty folder; refuse that so
/// a typo cannot mix a checkout into unrelated files.
fn validate_checkout_target(path: &Path) -> Result<(), SvnError> {
    let invalid = |reason| SvnError::InvalidPath { path: path.display().to_string(), reason };
    if !path.is_absolute() {
        return Err(invalid("checkout folder must be an absolute path"));
    }
    match std::fs::read_dir(path) {
        Ok(entries) => match entries.into_iter().next() {
            Some(_) => Err(invalid("folder already exists and is not empty")),
            None => Ok(()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match path.parent() {
            Some(parent) if parent.is_dir() => Ok(()),
            _ => Err(invalid("parent folder does not exist")),
        },
        Err(_) if path.is_file() => Err(invalid("a file with that name already exists")),
        Err(e) => Err(SvnError::Io(e)),
    }
}

/// A trailing `@` stops svn from reading an `@` in the URL as a peg revision.
fn peg_url(url: &str) -> String {
    format!("{}@", url.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkout_target_rules() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(validate_checkout_target(&tmp.path().join("new")).is_ok());
        assert!(validate_checkout_target(tmp.path()).is_ok(), "empty folder is fine");
        std::fs::write(tmp.path().join("f"), "x").unwrap();
        assert!(validate_checkout_target(tmp.path()).is_err(), "non-empty folder");
        assert!(validate_checkout_target(&tmp.path().join("f")).is_err(), "file");
        assert!(validate_checkout_target(&tmp.path().join("missing/new")).is_err(), "missing parent");
        assert!(validate_checkout_target(Path::new("relative")).is_err());
    }
}

/// `scheme://host:port` of a repository URL, used to group logins per
/// server. User info and paths are dropped; scheme and host are lowercased.
pub fn server_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host_port.is_empty() {
        return None;
    }
    Some(format!("{}://{}", scheme.to_ascii_lowercase(), host_port.to_ascii_lowercase()))
}

#[cfg(test)]
mod origin_tests {
    use super::server_origin;

    #[test]
    fn origins() {
        assert_eq!(server_origin("svn://localhost/demo/trunk").as_deref(), Some("svn://localhost"));
        assert_eq!(server_origin("HTTPS://User@Example.com:8443/svn/x").as_deref(), Some("https://example.com:8443"));
        assert_eq!(server_origin("svn+ssh://me@host/repo").as_deref(), Some("svn+ssh://host"));
        assert_eq!(server_origin("not a url"), None);
    }
}
