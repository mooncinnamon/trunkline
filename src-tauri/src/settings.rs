//! App settings that the backend needs (the svn executable), stored as JSON
//! in the app's data folder. Display preferences live in the frontend.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use svn_core::Svn;

use crate::error::AppError;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// svn executable chosen by the user; `None` searches the usual places.
    #[serde(default)]
    pub svn_path: Option<String>,
}

pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    /// Loads the settings; a missing or damaged file means defaults.
    pub fn new(data_dir: &Path) -> Self {
        let path = data_dir.join("settings.json");
        let current = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path, current: Mutex::new(current) }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().expect("settings poisoned").clone()
    }

    pub fn set(&self, settings: Settings) -> Result<(), AppError> {
        let internal = |e: std::io::Error| AppError::Internal { message: e.to_string() };
        let mut current = self.current.lock().expect("settings poisoned");
        let dir = self.path.parent().expect("file has a parent");
        std::fs::create_dir_all(dir).map_err(internal)?;
        let tmp = self.path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&settings).map_err(|e| AppError::Internal { message: e.to_string() })?;
        std::fs::write(&tmp, bytes).map_err(internal)?;
        std::fs::rename(&tmp, &self.path).map_err(internal)?;
        *current = settings;
        Ok(())
    }

    /// The svn executable to use for newly opened working copies and server
    /// calls. Working copies already open keep the one they started with.
    pub fn svn(&self) -> Result<Svn, AppError> {
        Ok(Svn::locate(self.get().svn_path.as_deref().map(Path::new))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_and_survives_damage() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path());
        assert_eq!(store.get(), Settings::default());
        store.set(Settings { svn_path: Some("/opt/svn".into()) }).unwrap();
        assert_eq!(SettingsStore::new(dir.path()).get().svn_path.as_deref(), Some("/opt/svn"));

        std::fs::write(dir.path().join("settings.json"), b"{oops").unwrap();
        assert_eq!(SettingsStore::new(dir.path()).get(), Settings::default());
    }
}
