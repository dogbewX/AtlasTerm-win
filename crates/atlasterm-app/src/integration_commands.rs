//! Agent hook integrations and `atlas` PATH install: shell actions and the startup refresh.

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
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}
/// Hook status for every target (blocking file reads; call off the UI thread when possible).
pub fn status_now() -> Vec<IntegrationStatus> {
    installer(&path_installer()).status()
}

/// Kinds the first-run Integration Offer should list (not yet offered, hook mechanism only).
pub fn pending_offer_now() -> Vec<IntegrationStatus> {
    let statuses = status_now();
    let offered = load_offered(&LocalFileSystem, &config_path());
    pending_offer(&statuses, &offered)
}

/// Installs the hooks for `kinds` (ensuring `atlas.exe` first).
pub fn install_now(kinds: &[String]) -> Vec<IntegrationActionResult> {
    let path = path_installer();
    let installer = installer(&path);
    install_kinds(&path, &installer, kinds)
}

/// Removes one kind's hook.
pub fn uninstall_now(kind: &str) -> IntegrationActionResult {
    match installer(&path_installer()).uninstall(kind, false) {
        Ok(message) => IntegrationActionResult {
            kind: kind.to_string(),
            ok: true,
            message,
        },
        Err(error) => IntegrationActionResult {
            kind: kind.to_string(),
            ok: false,
            message: error.to_string(),
        },
    }
}

/// `atlas.exe` PATH registration status.
pub fn path_status_now() -> AtlasPathStatus {
    path_installer().status()
}

/// Installs or reinstalls `atlas.exe` on the user `PATH`.
pub fn path_install_now() -> Result<AtlasPathStatus, String> {
    let path = path_installer();
    path.install().map_err(|e| e.to_string())?;
    Ok(path.status())
}

/// Records `kinds` in `offered_integrations` so the offer never re-prompts for them.
pub fn mark_offered_now(kinds: &[String]) -> Result<(), String> {
    mark_offered(&LocalFileSystem, &config_path(), kinds).map_err(|e| e.to_string())
}

pub async fn integrations_status() -> Result<Vec<IntegrationStatus>, String> {
    blocking(|| Ok(status_now())).await
}
pub async fn integrations_pending_offer() -> Result<Vec<IntegrationStatus>, String> {
    blocking(|| Ok(pending_offer_now())).await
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
pub async fn atlas_path_status() -> Result<AtlasPathStatus, String> {
    blocking(|| Ok(path_installer().status())).await
}
pub async fn atlas_path_install() -> Result<AtlasPathStatus, String> {
    blocking(|| {
        let path = path_installer();
        path.install().map_err(|e| e.to_string())?;
        Ok(path.status())
    })
    .await
}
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io;

    use atlasterm_core::integrations::MemoryFileSystem;
    use atlasterm_win::path_install::{PathValueKind, UserEnvironment};

    use super::*;

    const BIN: &str = r"C:\Users\me\AppData\Local\AtlasTerm\bin";
    const BUNDLED: &str = r"C:\Program Files\AtlasTerm\atlas.exe";

    struct NoEnv;

    impl UserEnvironment for NoEnv {
        fn read_user_path(&self) -> io::Result<Option<(String, PathValueKind)>> {
            Ok(None)
        }
        fn write_user_path(&self, _value: &str) -> io::Result<()> {
            Ok(())
        }
        fn broadcast_environment_change(&self) {}
    }

    fn setup(bundled: bool) -> (Arc<MemoryFileSystem>, AtlasPathInstaller, IntegrationInstaller) {
        let fs = Arc::new(MemoryFileSystem::new());
        if bundled {
            fs.insert(BUNDLED, b"atlas-cli".to_vec());
        }
        let path = AtlasPathInstaller::new(
            Box::new(NoEnv),
            fs.clone(),
            BIN,
            Some(PathBuf::from(BUNDLED)),
        );
        let env = HashMap::from([("USERPROFILE".to_string(), r"C:\Users\me".to_string())]);
        let installer = IntegrationInstaller::new(fs.clone(), env, path.installed_atlas_path());
        (fs, path, installer)
    }

    fn kinds(list: &[&str]) -> Vec<String> {
        list.iter().map(|kind| kind.to_string()).collect()
    }

    #[test]
    fn install_kinds_fails_every_kind_without_touching_configs_when_binary_missing() {
        let (fs, path, installer) = setup(false);
        let results = install_kinds(&path, &installer, &kinds(&["claude", "codex"]));
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].kind, "claude");
        assert_eq!(results[1].kind, "codex");
        for result in &results {
            assert!(!result.ok);
            assert!(result.message.starts_with("could not install atlas.exe"));
        }
        assert!(fs.paths().is_empty());
    }

    #[test]
    fn install_kinds_installs_binary_then_reports_each_kind_in_request_order() {
        let (fs, path, installer) = setup(true);
        let results = install_kinds(&path, &installer, &kinds(&["codex", "nope", "claude"]));
        let order: Vec<_> = results.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(order, ["codex", "nope", "claude"]);
        assert!(results[0].ok);
        assert!(!results[1].ok);
        assert!(results[2].ok);
        assert!(fs.get(path.installed_atlas_path()).is_some());
    }
}
