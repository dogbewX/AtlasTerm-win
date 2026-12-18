//! Spec 04 (app-host) acceptance criterion 2 and related wiring checks, done by reading the
//! crate sources (the native shell needs a running app, which tests must never launch).

use std::path::PathBuf;

fn src(file: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// Returns the body (between matching braces) of the first `fn <name>(` in `source`.
fn fn_body<'a>(source: &'a str, name: &str) -> &'a str {
    let needle = format!("fn {name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("`fn {name}` not found"));
    let open = start
        + source[start..]
            .find('{')
            .unwrap_or_else(|| panic!("`fn {name}` has no body"));
    let mut depth = 0usize;
    for (i, ch) in source[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[open..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces in `fn {name}`");
}

#[test]
fn pane_spawn_checks_the_eula_before_spawning() {
    let lib = src("lib.rs");
    let body = fn_body(&lib, "pane_spawn");
    let gate = body
        .find("ensure_spawn_allowed")
        .expect("pane_spawn must call ensure_spawn_allowed");
    if let Some(wrap) = body.find("wrap_launch_args") {
        assert!(gate < wrap, "EULA gate must run before launch args are built");
    }
    assert!(body.contains("eula_ok"), "pane_spawn must pass state.eula_ok()");
}

#[test]
fn pane_spawn_honours_shell_integration_and_output_logging_prefs() {
    let lib = src("lib.rs");
    let body = fn_body(&lib, "pane_spawn");
    assert!(body.contains("shell_integration"), "shell integration must be config-gated");
    assert!(body.contains("log_command_output"), "log_output must come from config");
    assert!(
        body.contains("command_output_limit_kb") || body.contains("output_limit_kb"),
        "output limit must be passed to the pane host"
    );
}

#[test]
fn pane_command_sink_reads_live_prefs() {
    let lib = src("lib.rs");
    let body = fn_body(&lib, "pane_spawn");
    let sink = &body[body
        .find("let command_sink")
        .expect("pane_spawn must build a command sink")..];
    assert!(
        sink.contains(".load().group_sessions_by_folder"),
        "group-by-folder must be read from config when CwdChanged arrives"
    );
    assert!(
        sink.contains(".load().log_command_output"),
        "log_command_output must be read from config when CommandEnded arrives"
    );
    assert!(!body.contains("let group_by_folder"), "no per-spawn group-by-folder snapshot");
    assert!(!body.contains("let log_output"), "no per-spawn log-output snapshot");
}

#[test]
fn pane_host_builds_parser_with_output_limit() {
    let host = src("pane_host.rs");
    assert!(host.contains("with_output_limit"));
    assert!(host.contains("output_limit_kb"));
}

#[test]
fn update_open_download_rechecks_the_allow_list() {
    let svc = src("update_service.rs");
    assert!(svc.contains("is_allowed_download"));
    let body = fn_body(&svc, "update_open_download");
    let check = body
        .find("is_allowed_download")
        .expect("update_open_download must re-check UpdatePolicy::is_allowed_download");
    let open = body
        .find("open_url")
        .expect("update_open_download must open the URL via shell_ui::open_url");
    assert!(check < open, "allow-list check must precede open_url");
}

#[test]
fn update_service_uses_feed_url_and_debug_gated_override() {
    let svc = src("update_service.rs");
    assert!(svc.contains("FEED_URL"));
    assert!(svc.contains("ATLASTERM_UPDATE_FEED_URL"));
    assert!(svc.contains("WinHttpFetcher"));
    assert!(svc.contains("debug_assertions"));
}

#[test]
fn settings_and_update_commands_are_registered() {
    let lib = src("lib.rs");
    assert!(lib.contains("mod settings_commands"));
    assert!(lib.contains("mod update_service"));
    assert!(!lib.contains("generate_handler!"), "no web-host command registration");
    let services = format!("{}\n{}", src("settings_commands.rs"), src("update_service.rs"));
    for cmd in [
        "app_launch_state",
        "eula_accept",
        "app_quit",
        "eula_info",
        "default_folder_pick",
        "default_folder_set",
        "config_get",
        "config_update",
        "themes_list",
        "open_data_folder",
        "agents_reload_manifests",
        "agent_launch_override_set",
        "shell_integration_snippet",
        "registry_clear_ended_history",
        "open_settings_window",
        "update_check_now",
        "update_current_notice",
        "update_show_banner",
        "update_skip_version",
        "update_open_download",
    ] {
        assert!(
            services.contains(&format!("pub fn {cmd}("))
                || services.contains(&format!("pub async fn {cmd}(")),
            "`{cmd}` must stay reachable as a plain in-process function"
        );
    }
}

#[test]
fn open_data_folder_only_allows_themes_and_agents() {
    let cmds = src("settings_commands.rs");
    let body = fn_body(&cmds, "open_data_folder");
    assert!(body.contains("\"themes\""));
    assert!(body.contains("\"agents\""));
}

#[test]
fn settings_window_matches_sessions_window_pattern() {
    let cmds = src("settings_commands.rs");
    let body = fn_body(&cmds, "open_settings_window");
    assert!(body.contains("\"settings\""), "window label must be `settings`");
    assert!(body.contains("window=settings"));
    assert!(body.contains("settings-window-tab"));
}

#[test]
fn registry_clear_ended_history_prunes_and_emits() {
    let cmds = src("settings_commands.rs");
    let body = fn_body(&cmds, "registry_clear_ended_history");
    assert!(body.contains("prune_sessions_older_than"));
    assert!(body.contains("registry-changed"));
}

#[test]
fn exit_skips_flush_when_eula_not_accepted() {
    let lib = src("lib.rs");
    let body = fn_body(&lib, "graceful_shutdown");
    let flush = body.find("flush()").expect("sessions.flush() on shutdown");
    assert!(
        body[..flush].contains("eula_ok"),
        "shutdown must check eula_ok() before flushing session.json"
    );
}
