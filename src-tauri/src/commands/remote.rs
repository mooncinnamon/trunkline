//! Commands that talk to a server: URL checks, login, certificates, checkout.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use svn_core::cert::{self, ServerCertificate};
use svn_core::{Auth, CertFailure, CheckoutDepth, CheckoutRequest, Credentials, RemoteInfo, WorkingCopyInfo};
use tauri::{AppHandle, Manager, State};
use tauri::ipc::Channel;

use crate::bookmarks::BookmarkStore;
use crate::commands::working_copy::{bookmark_for, register};
use crate::error::AppError;
use crate::settings::SettingsStore;
use crate::state::{Operations, SessionLogins, WcRegistry};

/// Looks up a repository URL, using this session's login for its server.
#[tauri::command]
#[specta::specta]
pub async fn check_remote_url(
    url: String,
    logins: State<'_, SessionLogins>,
    settings: State<'_, SettingsStore>,
) -> Result<RemoteInfo, AppError> {
    let svn = settings.svn()?;
    let login = logins.for_url(&url);
    Ok(svn.remote_info(url.trim(), login.auth()).await?)
}

/// Verifies a login against `url` and, if it works, uses it for that server
/// for the rest of the session. With `remember`, svn also saves it in the
/// macOS Keychain so it is used next time too.
#[tauri::command]
#[specta::specta]
pub async fn login(
    url: String,
    username: String,
    password: String,
    remember: bool,
    logins: State<'_, SessionLogins>,
    settings: State<'_, SettingsStore>,
) -> Result<(), AppError> {
    if username.trim().is_empty() {
        return Err(AppError::InvalidInput { message: "username is empty".into() });
    }
    let svn = settings.svn()?;
    let credentials = Credentials { username: username.trim().to_owned(), password };
    svn.remote_info(&url, Auth { credentials: Some(&credentials), save: remember }).await?;
    logins.set(&url, credentials, remember);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn get_server_certificate(url: String) -> Result<ServerCertificate, AppError> {
    Ok(cert::fetch_server_certificate(&url).await?)
}

/// Trusts the server's certificate permanently (in svn's own trust store, so
/// the svn command line trusts it too). `fingerprint` must match the one
/// shown to the user, or nothing is trusted.
#[tauri::command]
#[specta::specta]
pub async fn trust_server_certificate(
    url: String,
    fingerprint: String,
    failures: Vec<CertFailure>,
    settings: State<'_, SettingsStore>,
) -> Result<(), AppError> {
    let svn = settings.svn()?;
    cert::trust_server_certificate(&svn, &url, &fingerprint, &failures).await?;
    Ok(())
}

#[derive(Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OperationProgress {
    pub files: u32,
    pub current: String,
}

/// Checks out `url` into `path`, reporting progress on `on_progress`, then
/// opens it and adds it to the repository list. Cancel with
/// `cancel_operation(operation_id)`.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn checkout(
    url: String,
    path: String,
    revision: Option<u32>,
    depth: CheckoutDepth,
    operation_id: String,
    on_progress: Channel<OperationProgress>,
    logins: State<'_, SessionLogins>,
    operations: State<'_, Operations>,
    // One handle for the stores: commands take at most 10 arguments.
    app: AppHandle,
) -> Result<WorkingCopyInfo, AppError> {
    let svn = app.state::<SettingsStore>().svn()?;
    let login = logins.for_url(&url);
    let target = Path::new(&path);
    let req = CheckoutRequest { url: url.trim(), path: target, revision, depth };

    let op = operations.start(&operation_id);
    let mut files = 0u32;
    let mut last_sent = Instant::now() - Duration::from_secs(1);
    let mut on_path = |p: &str| {
        files += 1;
        // Throttle: a large checkout prints tens of thousands of lines.
        if last_sent.elapsed() >= Duration::from_millis(100) {
            last_sent = Instant::now();
            let _ = on_progress.send(OperationProgress { files, current: p.to_owned() });
        }
    };

    let result = tokio::select! {
        r = svn.checkout(&req, login.auth(), &mut on_path) => r.map_err(AppError::from),
        // Dropping the checkout future kills svn (kill_on_drop).
        _ = op.notify.notified() => Err(AppError::Cancelled),
    };
    drop(op);
    result?;

    let info = register(&svn, target, &app.state::<WcRegistry>()).await?;
    app.state::<BookmarkStore>().touch(bookmark_for(&info))?;
    Ok(info)
}

#[tauri::command]
#[specta::specta]
pub fn cancel_operation(operation_id: String, operations: State<'_, Operations>) -> bool {
    operations.cancel(&operation_id)
}
