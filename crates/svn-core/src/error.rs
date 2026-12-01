use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum SvnError {
    #[error("svn executable not found (searched: {searched:?})")]
    NotFound { searched: Vec<PathBuf> },

    #[error("failed to run svn: {0}")]
    Io(#[from] std::io::Error),

    #[error("svn exited with code {code:?}: {stderr}")]
    CommandFailed {
        code: Option<i32>,
        stderr: String,
        /// svn error codes found in stderr, e.g. `E155007`.
        error_codes: Vec<String>,
    },

    #[error("could not parse svn output: {0}")]
    Parse(String),

    #[error("invalid path {path:?}: {reason}")]
    InvalidPath { path: String, reason: &'static str },

    #[error("cannot commit {path:?}: {reason}")]
    NotCommittable { path: String, reason: &'static str },

    /// Marking a text conflict resolved while `<<<<<<<` markers remain.
    #[error("{path:?} still contains conflict markers")]
    ConflictMarkersRemain { path: String },

    /// The operation needs a working copy without local changes (merge).
    #[error("the working copy has {count} local changes")]
    LocalChanges { count: u32 },

    /// A branch or tag with that name already exists.
    #[error("{url} already exists")]
    AlreadyExists { url: String },
}

/// What the user can do about a failed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// No usable credentials, or the server rejected them.
    AuthRequired,
    /// Logged in, but the account lacks permission.
    AccessDenied,
    /// The https server's certificate failed verification.
    CertificateUntrusted(Vec<CertFailure>),
    Other,
}

/// Certificate verification failures as svn names them
/// (`--trust-server-cert-failures`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum CertFailure {
    UnknownCa,
    CnMismatch,
    Expired,
    NotYetValid,
    Other,
}

impl CertFailure {
    /// Bit used for this failure in svn's certificate trust cache.
    pub(crate) fn svn_bit(self) -> u32 {
        match self {
            CertFailure::NotYetValid => 0x1,
            CertFailure::Expired => 0x2,
            CertFailure::CnMismatch => 0x4,
            CertFailure::UnknownCa => 0x8,
            CertFailure::Other => 0x4000_0000,
        }
    }
}

impl SvnError {
    pub fn has_code(&self, code: &str) -> bool {
        matches!(self, SvnError::CommandFailed { error_codes, .. } if error_codes.iter().any(|c| c == code))
    }

    pub fn kind(&self) -> ErrorKind {
        let SvnError::CommandFailed { stderr, .. } = self else { return ErrorKind::Other };
        if self.has_code("E230001") {
            return ErrorKind::CertificateUntrusted(parse_cert_failures(stderr));
        }
        // svnserve reports both a missing login and a missing permission as
        // E170001; only the latter says "Authorization failed".
        if self.has_code("E170001") && stderr.contains("Authorization failed") {
            return ErrorKind::AccessDenied;
        }
        if self.has_code("E215004") || self.has_code("E170001") {
            return ErrorKind::AuthRequired;
        }
        if self.has_code("E175013") || self.has_code("E220001") {
            return ErrorKind::AccessDenied;
        }
        ErrorKind::Other
    }
}

/// Parses `E230001: Server SSL certificate verification failed: certificate
/// issued for a different hostname, issuer is not trusted`.
fn parse_cert_failures(stderr: &str) -> Vec<CertFailure> {
    let Some(reasons) = stderr.lines().find_map(|l| l.split_once("verification failed: ").map(|(_, r)| r)) else {
        return vec![CertFailure::Other];
    };
    let mut failures = Vec::new();
    for reason in reasons.split(", ") {
        let failure = match reason.trim() {
            "issuer is not trusted" => CertFailure::UnknownCa,
            "certificate issued for a different hostname" => CertFailure::CnMismatch,
            "certificate has expired" => CertFailure::Expired,
            "certificate is not yet valid" => CertFailure::NotYetValid,
            _ => CertFailure::Other,
        };
        if !failures.contains(&failure) {
            failures.push(failure);
        }
    }
    failures
}

/// Extracts svn error codes (`E` followed by six digits) from stderr text.
pub(crate) fn extract_error_codes(stderr: &str) -> Vec<String> {
    let bytes = stderr.as_bytes();
    let mut codes = Vec::new();
    let mut i = 0;
    while i + 7 <= bytes.len() {
        let is_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if is_boundary && bytes[i] == b'E' && bytes[i + 1..i + 7].iter().all(u8::is_ascii_digit) {
            let after_ok = bytes.get(i + 7).is_none_or(|b| !b.is_ascii_alphanumeric());
            if after_ok {
                let code = stderr[i..i + 7].to_string();
                if !codes.contains(&code) {
                    codes.push(code);
                }
                i += 7;
                continue;
            }
        }
        i += 1;
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_codes_from_svn_stderr() {
        let stderr = "svn: E155007: '/x' is not a working copy\nsvn: E200009: Could not display info\nsvn: E155007: again";
        assert_eq!(extract_error_codes(stderr), vec!["E155007", "E200009"]);
    }

    fn failed(stderr: &str) -> SvnError {
        SvnError::CommandFailed { code: Some(1), error_codes: extract_error_codes(stderr), stderr: stderr.into() }
    }

    #[test]
    fn classifies_errors_seen_from_real_servers() {
        // Captured from the dev server in dev/docker-compose.yml.
        assert_eq!(failed("svn: E170013: Unable to connect\nsvn: E170001: Can't get username or password").kind(), ErrorKind::AuthRequired);
        assert_eq!(failed("svn: E170001: Authentication error from server: Password incorrect").kind(), ErrorKind::AuthRequired);
        assert_eq!(failed("svn: E215004: No more credentials or we tried too many times.\nAuthentication failed").kind(), ErrorKind::AuthRequired);
        assert_eq!(failed("svn: E170001: Authorization failed").kind(), ErrorKind::AccessDenied);
        assert_eq!(failed("svn: E175013: Access to '/svn/demo/!svn/me' forbidden").kind(), ErrorKind::AccessDenied);
        assert_eq!(
            failed("svn: E170013: Unable to connect\nsvn: E230001: Server SSL certificate verification failed: certificate issued for a different hostname, issuer is not trusted").kind(),
            ErrorKind::CertificateUntrusted(vec![CertFailure::CnMismatch, CertFailure::UnknownCa])
        );
        assert_eq!(
            failed("svn: E230001: Server SSL certificate verification failed: certificate has expired, something new").kind(),
            ErrorKind::CertificateUntrusted(vec![CertFailure::Expired, CertFailure::Other])
        );
        assert_eq!(failed("svn: E155007: not a working copy").kind(), ErrorKind::Other);
    }

    #[test]
    fn ignores_lookalikes() {
        assert!(extract_error_codes("FILE1234567 E12345 XE123456").is_empty());
    }
}
