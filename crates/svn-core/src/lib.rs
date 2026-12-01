//! Subversion CLI wrapper.
//!
//! Every call goes through [`Svn`], which runs the `svn` binary with a fixed
//! locale and `--non-interactive`, so output stays parseable and svn never
//! blocks waiting for a prompt the app cannot answer. [`WorkingCopy`] adds the
//! per-working-copy operations used by the app.

pub mod binary;
pub mod blame;
pub mod branches;
pub mod cert;
pub mod conflict;
pub mod error;
pub mod log;
pub mod model;
mod parse;
pub mod remote;
pub mod runner;
pub mod working_copy;
mod wc_ops;
mod xml;

pub use blame::{Blame, BlameLine};
pub use binary::{MIN_SUPPORTED_VERSION, SvnVersion, locate_svn};
pub use branches::{BranchItem, BranchKind, BranchList, Layout, MergeCandidate, MergeResult, detect_layout, repo_url, validate_branch_name};
pub use conflict::{Conflict, ConflictKind, ResolveChoice, has_conflict_markers};
pub use error::{CertFailure, ErrorKind, SvnError};
pub use log::{ChangeAction, ChangedPath, LogEntry, LogPage, LogQuery, NodeKind};
pub use model::*;
pub use runner::{Auth, Credentials, RunOptions, Svn, SvnOutput};
pub use remote::{CheckoutDepth, CheckoutRequest, RemoteInfo, server_origin};
pub use wc_ops::validate_changelist_name;
pub use working_copy::WorkingCopy;
