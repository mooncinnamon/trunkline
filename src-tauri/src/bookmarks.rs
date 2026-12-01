//! The repository list ("bookmarks") shown on the start screen, stored as
//! JSON in the app's data folder.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryBookmark {
    /// Working copy root; also the bookmark's identity.
    pub root: String,
    pub name: String,
    pub url: String,
    pub relative_url: String,
    /// Whether the folder still exists (computed when listing).
    #[serde(default, skip_deserializing)]
    pub exists: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    /// Most recently opened first.
    repositories: Vec<RepositoryBookmark>,
}

pub struct BookmarkStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl BookmarkStore {
    pub fn new(data_dir: &Path) -> Self {
        Self { path: data_dir.join("repositories.json"), lock: Mutex::new(()) }
    }

    pub fn list(&self) -> Result<Vec<RepositoryBookmark>, AppError> {
        let _guard = self.lock.lock().expect("bookmarks poisoned");
        let mut list = self.load()?.repositories;
        for b in &mut list {
            b.exists = Path::new(&b.root).is_dir();
        }
        Ok(list)
    }

    /// Adds or refreshes a bookmark and moves it to the top.
    pub fn touch(&self, bookmark: RepositoryBookmark) -> Result<(), AppError> {
        let _guard = self.lock.lock().expect("bookmarks poisoned");
        let mut file = self.load()?;
        file.repositories.retain(|b| b.root != bookmark.root);
        file.repositories.insert(0, bookmark);
        self.save(&file)
    }

    /// Removes the bookmark only; the working copy on disk is untouched.
    pub fn remove(&self, root: &str) -> Result<(), AppError> {
        let _guard = self.lock.lock().expect("bookmarks poisoned");
        let mut file = self.load()?;
        file.repositories.retain(|b| b.root != root);
        self.save(&file)
    }

    fn load(&self) -> Result<File, AppError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| internal(format!("{} is damaged: {e}", self.path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(File::default()),
            Err(e) => Err(internal(e)),
        }
    }

    /// Writes to a temporary file first so a crash cannot leave half a file.
    fn save(&self, file: &File) -> Result<(), AppError> {
        let dir = self.path.parent().expect("file has a parent");
        std::fs::create_dir_all(dir).map_err(internal)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(file).map_err(internal)?).map_err(internal)?;
        std::fs::rename(&tmp, &self.path).map_err(internal)
    }
}

fn internal(e: impl std::fmt::Display) -> AppError {
    AppError::Internal { message: e.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bm(root: &str) -> RepositoryBookmark {
        RepositoryBookmark { root: root.into(), name: "n".into(), url: "u".into(), relative_url: "^/".into(), exists: false }
    }

    #[test]
    fn touch_orders_by_recency_and_remove_only_drops_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = BookmarkStore::new(dir.path());
        assert!(store.list().unwrap().is_empty());

        let real = dir.path().join("wc");
        std::fs::create_dir(&real).unwrap();
        store.touch(bm(real.to_str().unwrap())).unwrap();
        store.touch(bm("/gone")).unwrap();
        store.touch(bm(real.to_str().unwrap())).unwrap();

        let list = store.list().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].root, real.to_str().unwrap());
        assert!(list[0].exists && !list[1].exists);

        store.remove("/gone").unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(real.is_dir());
    }
}
