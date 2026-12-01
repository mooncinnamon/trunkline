use serde::Serialize;
use svn_core::{CertFailure, ErrorKind, SvnError};

/// Error shape sent to the frontend. Kept separate from `SvnError` so the IPC
/// contract does not change when svn-core internals do.
#[derive(Debug, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AppError {
    SvnNotFound { searched: Vec<String> },
    /// The server wants a (different) login. The frontend asks for one and retries.
    AuthRequired { message: String },
    /// Logged in, but the account may not do this.
    AccessDenied { message: String },
    /// The https certificate is not trusted yet. The frontend shows it and retries once trusted.
    CertificateUntrusted { message: String, failures: Vec<CertFailure> },
    SvnFailed { message: String, error_codes: Vec<String> },
    /// The frontend referred to a working copy that was not opened.
    NotOpened { root: String },
    InvalidInput { message: String },
    /// Resolving as-is was refused because conflict markers remain; the
    /// frontend may ask and retry with `force`.
    ConflictMarkersRemain { path: String },
    /// Merge needs a working copy without local changes.
    LocalChanges { count: u32 },
    AlreadyExists { url: String },
    Cancelled,
    Internal { message: String },
}

impl From<SvnError> for AppError {
    fn from(err: SvnError) -> Self {
        match err.kind() {
            ErrorKind::AuthRequired => return AppError::AuthRequired { message: stderr_of(&err) },
            ErrorKind::AccessDenied => return AppError::AccessDenied { message: stderr_of(&err) },
            ErrorKind::CertificateUntrusted(failures) => {
                return AppError::CertificateUntrusted { message: stderr_of(&err), failures };
            }
            ErrorKind::Other => {}
        }
        match err {
            SvnError::NotFound { searched } => AppError::SvnNotFound {
                searched: searched.iter().map(|p| p.display().to_string()).collect(),
            },
            SvnError::CommandFailed { stderr, error_codes, .. } => {
                AppError::SvnFailed { message: stderr.trim().to_string(), error_codes }
            }
            SvnError::ConflictMarkersRemain { path } => AppError::ConflictMarkersRemain { path },
            SvnError::LocalChanges { count } => AppError::LocalChanges { count },
            SvnError::AlreadyExists { url } => AppError::AlreadyExists { url },
            e @ (SvnError::InvalidPath { .. } | SvnError::NotCommittable { .. }) => {
                AppError::InvalidInput { message: e.to_string() }
            }
            other => AppError::Internal { message: other.to_string() },
        }
    }
}

fn stderr_of(err: &SvnError) -> String {
    match err {
        SvnError::CommandFailed { stderr, .. } => stderr.trim().to_string(),
        other => other.to_string(),
    }
}
