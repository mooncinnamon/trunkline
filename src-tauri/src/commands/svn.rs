use std::path::Path;

use serde::Serialize;
use svn_core::{MIN_SUPPORTED_VERSION, Svn};
use tauri::State;

use crate::error::AppError;
use crate::settings::{Settings, SettingsStore};

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SvnBinaryInfo {
    pub path: String,
    pub version: String,
    pub supported: bool,
    pub min_supported_version: String,
}

async fn describe(svn: &Svn) -> Result<SvnBinaryInfo, AppError> {
    let version = svn.version().await?;
    Ok(SvnBinaryInfo {
        path: svn.path().display().to_string(),
        version: version.to_string(),
        supported: version.is_supported(),
        min_supported_version: MIN_SUPPORTED_VERSION.to_string(),
    })
}

/// Finds the svn executable (the one set in Settings, if any) and reports its version.
#[tauri::command]
#[specta::specta]
pub async fn detect_svn(settings: State<'_, SettingsStore>) -> Result<SvnBinaryInfo, AppError> {
    describe(&settings.svn()?).await
}

#[tauri::command]
#[specta::specta]
pub fn get_settings(settings: State<'_, SettingsStore>) -> Settings {
    settings.get()
}

/// Uses `path` as the svn executable, or searches the usual places when it
/// is null or empty. The executable is checked (`svn --version`) before the
/// setting is saved. Working copies already open keep their svn until they
/// are opened again.
#[tauri::command]
#[specta::specta]
pub async fn set_svn_path(path: Option<String>, settings: State<'_, SettingsStore>) -> Result<SvnBinaryInfo, AppError> {
    let path = path.map(|p| p.trim().to_owned()).filter(|p| !p.is_empty());
    let svn = Svn::locate(path.as_deref().map(Path::new))?;
    let info = describe(&svn).await?;
    settings.set(Settings { svn_path: path })?;
    Ok(info)
}
