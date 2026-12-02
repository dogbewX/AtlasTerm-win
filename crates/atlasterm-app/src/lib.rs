//! Tauri v2 desktop backend for AtlasTerm-Win.

use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppBootstrapInfo {
    pub app_name: &'static str,
    pub version: &'static str,
    pub default_shell: String,
    pub data_dir: String,
    pub pipe_path: String,
    pub manifest_count: usize,
}

#[tauri::command]
fn get_bootstrap_info() -> AppBootstrapInfo {
    let manifest_count = atlasterm_core::agents::bundled_manifests()
        .map(|m| m.len())
        .unwrap_or(0);
    AppBootstrapInfo {
        app_name: atlasterm_core::APP_NAME,
        version: atlasterm_core::VERSION,
        default_shell: atlasterm_win::resolve_default_shell().display().to_string(),
        data_dir: atlasterm_win::data_dir().display().to_string(),
        pipe_path: atlasterm_win::default_pipe_path(),
        manifest_count,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_bootstrap_info])
        .run(tauri::generate_context!())
        .expect("error while running AtlasTerm");
}
