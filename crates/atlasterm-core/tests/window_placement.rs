//! Spec 11 criteria 1-2: `WindowPlacementConfig` clamping and `config.json` compatibility.
//!
//! Run with `cargo test -p atlasterm-core --test window_placement`.

use atlasterm_core::config::{AppConfig, MonitorLayout, ScreenRect, WindowPlacementConfig};
use serde_json::{json, Value};

const PRIMARY_WORK: ScreenRect = ScreenRect::new(0, 0, 1920, 1040);
const SECOND_WORK: ScreenRect = ScreenRect::new(1920, 0, 2560, 1400);

struct FakeLayout(Vec<ScreenRect>);

impl MonitorLayout for FakeLayout {
    fn work_areas(&self) -> Vec<ScreenRect> {
        self.0.clone()
    }
    fn primary_work_area(&self) -> ScreenRect {
        PRIMARY_WORK
    }
}

fn on_second_monitor(maximized: bool) -> WindowPlacementConfig {
    WindowPlacementConfig {
        x: 2200,
        y: 150,
        width: 1400,
        height: 900,
        maximized,
    }
}

#[test]
fn fully_visible_placement_is_unchanged() {
    let p = on_second_monitor(false);
    let both = FakeLayout(vec![PRIMARY_WORK, SECOND_WORK]);
    assert_eq!(p.clamp_with(&both), p);

    let primary_only = WindowPlacementConfig {
        x: 100,
        y: 80,
        width: 1200,
        height: 800,
        maximized: false,
    };
    assert_eq!(primary_only.clamp_with(&both), primary_only);
}

#[test]
fn removed_monitor_falls_back_to_the_primary_work_area() {
    // The second monitor was unplugged: only the primary remains.
    let p = on_second_monitor(false).clamp_with(&FakeLayout(vec![PRIMARY_WORK]));
    assert_eq!(
        p,
        WindowPlacementConfig {
            x: 520,
            y: 140,
            width: 1400,
            height: 900,
            maximized: false,
        }
    );
    assert!(p.x >= PRIMARY_WORK.x && p.x + p.width <= PRIMARY_WORK.right());
    assert!(p.y >= PRIMARY_WORK.y && p.y + p.height <= PRIMARY_WORK.bottom());
}

#[test]
fn completely_off_screen_falls_back_to_primary_even_with_no_monitors_reported() {
    let p = WindowPlacementConfig {
        x: -9000,
        y: 7000,
        width: 800,
        height: 600,
        maximized: false,
    };
    let clamped = p.clamp_to(&[], PRIMARY_WORK);
    assert_eq!((clamped.x, clamped.y), (0, 440));
    assert_eq!((clamped.width, clamped.height), (800, 600));
}

#[test]
fn maximized_flag_survives_clamping_and_a_json_round_trip() {
    let p = on_second_monitor(true);
    assert!(p.clamp_with(&FakeLayout(vec![PRIMARY_WORK])).maximized);

    let cfg = AppConfig {
        window_placement: Some(p),
        ..AppConfig::default()
    };
    let text = serde_json::to_string(&cfg).unwrap();
    let back: AppConfig = serde_json::from_str(&text).unwrap();
    assert_eq!(back.window_placement, Some(p));
    assert!(back.window_placement.unwrap().maximized);
}

#[test]
fn old_config_without_placement_loads_and_saves_the_new_field() {
    let old = json!({
        "eula_accepted_version": 1,
        "font_size": 14,
        "keep_running_in_tray": true
    });
    let cfg: AppConfig = serde_json::from_value(old.clone()).expect("old config.json loads");
    assert_eq!(cfg.window_placement, None);
    assert_eq!(cfg.font_size, 14);
    assert!(cfg.keep_running_in_tray);

    let tolerant = AppConfig::from_object(old.as_object().unwrap());
    assert_eq!(tolerant, cfg);

    let saved = serde_json::to_value(&cfg).unwrap();
    assert!(saved.as_object().unwrap().contains_key("window_placement"));
    assert_eq!(saved["window_placement"], Value::Null);

    let with_placement = AppConfig {
        window_placement: Some(on_second_monitor(false)),
        ..cfg
    };
    let saved = serde_json::to_value(&with_placement).unwrap();
    assert_eq!(
        saved["window_placement"],
        json!({"x": 2200, "y": 150, "width": 1400, "height": 900, "maximized": false})
    );
}

#[test]
fn window_placement_is_rust_owned_and_rejected_by_patches() {
    assert!(atlasterm_core::config::RUST_OWNED_KEYS.contains(&"window_placement"));
}
