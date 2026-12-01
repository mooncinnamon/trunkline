use std::fmt;
use std::path::{Path, PathBuf};

use crate::SvnError;

/// `--password-from-stdin` arrived in svn 1.10; older clients are rejected.
pub const MIN_SUPPORTED_VERSION: SvnVersion = SvnVersion { major: 1, minor: 10, patch: 0 };

/// Apps launched from Finder do not inherit the shell PATH, so the usual
/// install locations are checked explicitly before falling back to PATH.
const CANDIDATE_DIRS: &[&str] = &[
    "/opt/homebrew/bin", // Homebrew (Apple Silicon)
    "/usr/local/bin",    // Homebrew (Intel), manual installs
    "/opt/local/bin",    // MacPorts
    "/usr/bin",
];

/// Finds the svn executable. A user-configured path, when given, is the only
/// one tried so a wrong setting is reported instead of silently ignored.
pub fn locate_svn(override_path: Option<&Path>) -> Result<PathBuf, SvnError> {
    if let Some(path) = override_path {
        return if is_executable(path) {
            Ok(path.to_path_buf())
        } else {
            Err(SvnError::NotFound { searched: vec![path.to_path_buf()] })
        };
    }

    let path_dirs = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();

    let mut searched = Vec::new();
    for dir in CANDIDATE_DIRS.iter().map(PathBuf::from).chain(path_dirs) {
        let candidate = dir.join("svn");
        if searched.contains(&candidate) {
            continue;
        }
        if is_executable(&candidate) {
            return Ok(candidate);
        }
        searched.push(candidate);
    }
    Err(SvnError::NotFound { searched })
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct SvnVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SvnVersion {
    /// Parses `svn --version --quiet` output such as `1.14.5` or `1.14.5-dev`.
    pub fn parse(text: &str) -> Result<Self, SvnError> {
        let token = text.split_whitespace().next().unwrap_or("");
        let mut parts = token.split('.').map(|p| {
            p.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>()
        });
        let mut next = || parts.next().and_then(Result::ok);
        match (next(), next()) {
            (Some(major), Some(minor)) => Ok(SvnVersion { major, minor, patch: next().unwrap_or(0) }),
            _ => Err(SvnError::Parse(format!("unexpected svn version output: {text:?}"))),
        }
    }

    pub fn is_supported(&self) -> bool {
        *self >= MIN_SUPPORTED_VERSION
    }
}

impl fmt::Display for SvnVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(SvnVersion::parse("1.14.5\n").unwrap(), SvnVersion { major: 1, minor: 14, patch: 5 });
        assert_eq!(SvnVersion::parse("1.15.0-dev").unwrap().to_string(), "1.15.0");
        assert_eq!(SvnVersion::parse("1.9").unwrap(), SvnVersion { major: 1, minor: 9, patch: 0 });
        assert!(SvnVersion::parse("garbage").is_err());
    }

    #[test]
    fn minimum_version() {
        assert!(SvnVersion::parse("1.10.0").unwrap().is_supported());
        assert!(!SvnVersion::parse("1.9.7").unwrap().is_supported());
    }

    #[test]
    fn override_path_must_exist() {
        let err = locate_svn(Some(Path::new("/definitely/not/svn"))).unwrap_err();
        assert!(matches!(err, SvnError::NotFound { searched } if searched.len() == 1));
    }
}
