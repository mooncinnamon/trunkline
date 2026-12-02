use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use svn_core::{Auth, Credentials, WorkingCopy, server_origin};
use tokio::sync::Notify;

use crate::error::AppError;

/// An opened working copy and the repository it belongs to.
pub struct OpenWc {
    pub wc: WorkingCopy,
    pub repository_root: String,
}

/// Working copies opened in this session, keyed by root path. Commands only
/// act on registered roots, so the frontend cannot point svn at arbitrary
/// folders without going through `open_working_copy`.
#[derive(Default)]
pub struct WcRegistry(Mutex<HashMap<String, Arc<OpenWc>>>);

impl WcRegistry {
    pub fn get(&self, root: &str) -> Result<Arc<OpenWc>, AppError> {
        self.0
            .lock()
            .expect("registry poisoned")
            .get(root)
            .cloned()
            .ok_or_else(|| AppError::NotOpened { root: root.to_owned() })
    }

    /// Whether an svn command is running on any open working copy.
    pub fn any_busy(&self) -> bool {
        self.0.lock().expect("registry poisoned").values().any(|w| w.wc.is_busy())
    }

    /// Registers `wc`, keeping an existing instance for the same root so all
    /// callers share one per-working-copy lock.
    pub fn insert(&self, root: String, wc: OpenWc) -> Arc<OpenWc> {
        self.0.lock().expect("registry poisoned").entry(root).or_insert_with(|| Arc::new(wc)).clone()
    }
}

/// Logins entered in this session, per server (`scheme://host:port`). They
/// live only in memory; "remember" additionally lets svn save them in its
/// own Keychain-backed cache.
#[derive(Default)]
pub struct SessionLogins(Mutex<HashMap<String, (Credentials, bool)>>);

/// Credentials plus whether svn may cache them, for one call.
pub struct LoginForCall(Option<(Credentials, bool)>);

impl LoginForCall {
    pub fn auth(&self) -> Auth<'_> {
        match &self.0 {
            Some((c, save)) => Auth { credentials: Some(c), save: *save },
            None => Auth::default(),
        }
    }
}

impl SessionLogins {
    /// The login for the server of `url`, if one was entered this session.
    /// Without one, svn falls back to its own cache.
    pub fn for_url(&self, url: &str) -> LoginForCall {
        let found = server_origin(url).and_then(|o| self.0.lock().expect("logins poisoned").get(&o).cloned());
        LoginForCall(found)
    }

    pub fn set(&self, url: &str, credentials: Credentials, remember: bool) {
        if let Some(origin) = server_origin(url) {
            self.0.lock().expect("logins poisoned").insert(origin, (credentials, remember));
        }
    }
}

/// Cancel signals for long-running operations, keyed by an id the frontend picks.
#[derive(Default)]
pub struct Operations(Mutex<HashMap<String, Arc<Notify>>>);

impl Operations {
    pub fn start(&self, id: &str) -> OperationGuard<'_> {
        let notify = Arc::new(Notify::new());
        self.0.lock().expect("operations poisoned").insert(id.to_owned(), notify.clone());
        OperationGuard { ops: self, id: id.to_owned(), notify }
    }

    /// Whether a cancellable operation (checkout, update, merge…) is running.
    pub fn any_running(&self) -> bool {
        !self.0.lock().expect("operations poisoned").is_empty()
    }

    pub fn cancel(&self, id: &str) -> bool {
        match self.0.lock().expect("operations poisoned").get(id) {
            Some(n) => {
                // Stores a permit, so a cancel that races the start still lands.
                n.notify_one();
                true
            }
            None => false,
        }
    }
}

/// Removes the operation when dropped.
pub struct OperationGuard<'a> {
    ops: &'a Operations,
    id: String,
    pub notify: Arc<Notify>,
}

impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        self.ops.0.lock().expect("operations poisoned").remove(&self.id);
    }
}
