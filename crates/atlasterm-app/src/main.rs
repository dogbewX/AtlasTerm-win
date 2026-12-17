// Prevents additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// `AtlasTerm.exe`: a pure Win32 message loop hosting the native Direct2D shell (no WebView,
/// no localhost server, no external assets).
fn main() {
    atlasterm_app_lib::run();
}
