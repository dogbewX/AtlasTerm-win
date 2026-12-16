//! Agent hook integrations and `atlas` PATH install: Tauri commands and the startup refresh.

use std::path::PathBuf;
use std::sync::Arc;

use atlasterm_core::integrations::{
    load_offered, mark_offered, pending_offer, IntegrationInstaller, IntegrationStatus,
    LocalFileSystem,
};
use atlasterm_win::path_install::{AtlasPathInstaller, AtlasPathStatus};
use serde::Serialize;
use tracing::{info, warn};

/// Outcome of installing or removing one kind's hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationActionResult {
    pub kind: String,
    pub ok: bool,
    pub message: String,
}

/// `%LOCALAPPDATA%\AtlasTerm\config.json`, which holds `offered_integrations`.
fn config_path() -> PathBuf {
    atlasterm_win::data_dir().join("config.json")
}

fn path_installer() -> AtlasPathInstaller {
    AtlasPathInstaller::system()
}

fn installer(path: &AtlasPathInstaller) -> IntegrationInstaller {
    IntegrationInstaller::new(
        Arc::new(LocalFileSystem),
        std::env::vars().collect(),
        path.installed_atlas_path(),
    )
}

async fn blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn integrations_status() -> Result<Vec<IntegrationStatus>, String> {
    blocking(|| Ok(installer(&path_installer()).status())).await
}

#[tauri::command]
pub async fn integrations_pending_offer() -> Result<Vec<IntegrationStatus>, String> {
    blocking(|| {
        let statuses = installer(&path_installer()).status();
        let offered = load_offered(&LocalFileSystem, &config_path());
        Ok(pending_offer(&statuses, &offered))
    })
    .await
}

/// Installs the hook for each kind after making sure `<bin>\atlas.exe` exists; when the binary
/// cannot be installed, every kind fails with that message and no config is touched.
pub fn install_kinds(
    path: &AtlasPathInstaller,
    installer: &IntegrationInstaller,
    kinds: &[String],
) -> Vec<IntegrationActionResult> {
    if let Err(error) = path.ensure_binary() {
        let message = format!("could not install atlas.exe: {error}");
        return kinds
            .iter()
            .map(|kind| IntegrationActionResult {
                kind: kind.clone(),
                ok: false,
                message: message.clone(),
            })
            .collect();
    }
    kinds
        .iter()
        .map(|kind| match installer.install(kind) {
            Ok(message) => IntegrationActionResult {
                kind: kind.clone(),
                ok: true,
                message,
            },
            Err(error) => IntegrationActionResult {
                kind: kind.clone(),
                ok: false,
                message: error.to_string(),
            },
        })
        .collect()
}

#[tauri::command]
pub async fn integrations_install(
    kinds: Vec<String>,
) -> Result<Vec<IntegrationActionResult>, String> {
    blocking(move || {
        let path = path_installer();
        let installer = installer(&path);
        Ok(install_kinds(&path, &installer, &kinds))
    })
    .await
}

#[tauri::command]
pub async fn integrations_uninstall(
    kind: String,
    restore_backup: bool,
) -> Result<IntegrationActionResult, String> {
    blocking(move || {
        let result = installer(&path_installer()).uninstall(&kind, restore_backup);
        Ok(match result {
            Ok(message) => IntegrationActionResult {
                kind,
                ok: true,
                message,
            },
            Err(error) => IntegrationActionResult {
                kind,
                ok: false,
                message: error.to_string(),
            },
        })
    })
    .await
}

#[tauri::command]
pub async fn atlas_path_status() -> Result<AtlasPathStatus, String> {
    blocking(|| Ok(path_installer().status())).await
}

#[tauri::command]
pub async fn atlas_path_install() -> Result<AtlasPathStatus, String> {
    blocking(|| {
        let path = path_installer();
        path.install().map_err(|e| e.to_string())?;
        Ok(path.status())
    })
    .await
}

#[tauri::command]
pub async fn integrations_mark_offered(kinds: Vec<String>) -> Result<(), String> {
    blocking(move || {
        mark_offered(&LocalFileSystem, &config_path(), &kinds).map_err(|e| e.to_string())
    })
    .await
}

/// Startup maintenance: refreshes an outdated installed `atlas.exe` and rewrites stale hook
/// commands. Runs on its own thread so it never delays window creation.
pub fn spawn_startup_refresh() {
    let spawned = std::thread::Builder::new()
        .name("integrations-refresh".into())
        .spawn(|| {
            let outcome = std::panic::catch_unwind(|| {
                let path = path_installer();
                let status = path.status();
                if status.binary_installed && status.bundled_cli.is_some() && !status.up_to_date {
                    match path.ensure_binary() {
                        Ok(dest) => info!(path = %dest.display(), "refreshed installed atlas.exe"),
                        Err(error) => warn!(%error, "could not refresh installed atlas.exe"),
                    }
                }
                for message in installer(&path).refresh_installed() {
                    info!("{message}");
                }
            });
            if outcome.is_err() {
                warn!("integration refresh panicked");
            }
        });
    if let Err(error) = spawned {
        warn!(%error, "could not start integration refresh thread");
    }
}
