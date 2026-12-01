//! Watches the open working copy for changes made outside the app (an
//! editor saving a file, a terminal `svn` command) and tells the frontend to
//! refresh its status.

use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Changes closer together than this are reported once.
const QUIET: Duration = Duration::from_millis(200);
/// How often to check whether the app's own svn operation has finished.
const BUSY_POLL: Duration = Duration::from_millis(100);

/// The single active watch; watching another working copy replaces it.
#[derive(Default)]
pub struct WcWatcher(Mutex<Option<Watch>>);

impl WcWatcher {
    pub fn replace(&self, watch: Watch) {
        *self.0.lock().expect("watcher poisoned") = Some(watch);
    }

    pub fn is_watching(&self, root: &Path) -> bool {
        self.0.lock().expect("watcher poisoned").as_ref().is_some_and(|w| w.root == root)
    }
}

pub struct Watch {
    root: PathBuf,
    _watcher: RecommendedWatcher,
    task: JoinHandle<()>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Starts watching `root`. `on_change` runs at most once per burst of
/// changes, and never while `is_busy()` (the app's own svn command is
/// running and will refresh the view itself), but once right after it.
pub fn watch(
    root: &Path,
    is_busy: impl Fn() -> bool + Send + 'static,
    on_change: impl Fn() + Send + 'static,
) -> notify::Result<Watch> {
    // FSEvents reports real paths (e.g. /private/var/… for /var/…).
    let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let (tx, mut rx) = mpsc::unbounded_channel::<()>();

    let filter_root = real_root.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if event.paths.iter().any(|p| is_relevant(&filter_root, p)) {
            let _ = tx.send(());
        }
    })?;
    watcher.watch(&real_root, RecursiveMode::Recursive)?;

    let task = tokio::spawn(async move {
        while rx.recv().await.is_some() {
            // Wait for the burst to end.
            loop {
                match tokio::time::timeout(QUIET, rx.recv()).await {
                    Ok(Some(())) => continue,
                    Ok(None) => return,
                    Err(_) => break,
                }
            }
            while is_busy() {
                tokio::time::sleep(BUSY_POLL).await;
                while rx.try_recv().is_ok() {}
            }
            on_change();
        }
    });

    Ok(Watch { root: root.to_path_buf(), _watcher: watcher, task })
}

/// Everything in the working copy except svn's own administrative files.
/// `.svn/wc.db` counts, so a `svn add` or `svn commit` run in a terminal
/// also refreshes the view. (Read-only svn commands such as `status` do not
/// write it, so the app's own refresh does not trigger another one.)
fn is_relevant(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else { return false };
    let mut parts = rel.components();
    match parts.next() {
        Some(Component::Normal(first)) if first == ".svn" => {
            matches!((parts.next(), parts.next()), (Some(Component::Normal(f)), None) if f == "wc.db")
        }
        _ => !rel.components().any(|c| c == Component::Normal(".svn".as_ref())),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Instant;

    use super::*;

    #[test]
    fn ignores_svn_admin_files_except_wc_db() {
        let root = Path::new("/w");
        assert!(is_relevant(root, Path::new("/w/a.txt")));
        assert!(is_relevant(root, Path::new("/w/d/b.txt")));
        assert!(is_relevant(root, Path::new("/w/.svn/wc.db")));
        assert!(!is_relevant(root, Path::new("/w/.svn/wc.db-journal")));
        assert!(!is_relevant(root, Path::new("/w/.svn/pristine/ab/abc.svn-base")));
        assert!(!is_relevant(root, Path::new("/w/.svn/tmp/x")));
        assert!(!is_relevant(root, Path::new("/other/a.txt")));
    }

    /// The M4 target: an outside edit reaches the app within a second.
    #[tokio::test]
    async fn reports_an_outside_edit_within_a_second_once_per_burst() {
        let dir = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _w = watch(dir.path(), || false, move || {
            c.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        // FSEvents needs a moment before it starts delivering, and on a slow
        // machine (CI) it may still report the temp dir's own creation
        // afterwards. Wait until it has been quiet for a while, then count
        // only the burst below.
        let mut seen = usize::MAX;
        while calls.load(Ordering::SeqCst) != seen {
            seen = calls.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
        calls.store(0, Ordering::SeqCst);

        let start = Instant::now();
        for i in 0..20 {
            std::fs::write(dir.path().join(format!("f{i}.txt")), "x").unwrap();
        }
        while calls.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(3) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let elapsed = start.elapsed();
        assert!(calls.load(Ordering::SeqCst) >= 1, "no change reported");
        assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");

        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one burst, one refresh");
    }

    #[tokio::test]
    async fn holds_changes_while_busy() {
        let dir = tempfile::tempdir().unwrap();
        let busy = Arc::new(AtomicBool::new(true));
        let calls = Arc::new(AtomicUsize::new(0));
        let (b, c) = (busy.clone(), calls.clone());
        let _w = watch(dir.path(), move || b.load(Ordering::SeqCst), move || {
            c.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;

        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        busy.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
