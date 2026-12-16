//! Acceptance tests for `update` (spec C.10, criterion 3).
//!
//! Run with `cargo test -p atlasterm-core update::`.

#[path = "support/prefs.rs"]
mod support;

mod update {
    mod version {
        use atlasterm_core::update::AppVersion;

        fn v(s: &str) -> AppVersion {
            AppVersion::parse(s).unwrap_or_else(|| panic!("{s:?} should parse"))
        }

        #[test]
        fn comparison_table() {
            assert_eq!(v("1.0"), v("1.0.0"));
            assert!(v("1.0.10") > v("1.0.9"));
            assert!(v("2.0") > v("1.9.9"));
            assert_eq!(v("v1.2"), v("1.2"));
            assert_eq!(v("V1.2"), v("1.2.0"));
            assert!(v("1.2.1") > v("1.2"));
            assert!(v("0.1.0") < v("0.2"));
        }

        #[test]
        fn rejects_invalid() {
            for bad in ["1.a", "", "1..2", "v", "1.", ".1", "1.-2", "vv1.2", "1.٣"] {
                assert!(AppVersion::parse(bad).is_none(), "{bad:?} must not parse");
            }
        }

        #[test]
        fn displays_dotted() {
            assert_eq!(v("v1.2.3").to_string(), "1.2.3");
            assert_eq!(v("10.0").to_string(), "10.0");
        }
    }

    mod manifest {
        use atlasterm_core::update::{UpdateManifest, FEED_URL, SLUG};
        use serde_json::{json, Value};

        const BASE: &str =
            "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/";
        const DMG: &str = "https://github.com/dogbewX/AtlasSuite/raw/main/releases/mac/atlasterm/AtlasTerm-2.0.6.dmg";

        fn feed(app: Value) -> Vec<u8> {
            json!({ "schema": 1, "apps": { "atlasterm": app, "atlasimage": { "version": "3.0" } } })
                .to_string()
                .into_bytes()
        }

        fn url(file: &str) -> String {
            format!("{BASE}{file}")
        }

        #[test]
        fn constants() {
            assert_eq!(
                FEED_URL,
                "https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/versions.json"
            );
            assert_eq!(SLUG, "atlasterm");
        }

        #[test]
        fn mac_only_entry_gives_none() {
            let bytes = feed(json!({ "version": "2.0.6", "released": "2026-10-01", "dmg": DMG }));
            assert!(UpdateManifest::entry(&bytes, "atlasterm").is_none());
        }

        #[test]
        fn windows_object_installer_wins_and_overrides_version() {
            let bytes = feed(json!({
                "name": "AtlasTerm",
                "version": "2.0.6",
                "released": "2026-10-01",
                "dmg": DMG,
                "exe": url("flat.exe"),
                "windows": {
                    "version": "0.3.0",
                    "released": "2026-12-01",
                    "installer": url("AtlasTerm-0.3.0-setup.exe"),
                    "msi": url("AtlasTerm-0.3.0.msi"),
                    "zip": url("AtlasTerm-0.3.0.zip")
                }
            }));
            let e = UpdateManifest::entry(&bytes, "atlasterm").expect("entry");
            assert_eq!(e.version.to_string(), "0.3.0");
            assert_eq!(e.released.as_deref(), Some("2026-12-01"));
            assert_eq!(e.download_url, url("AtlasTerm-0.3.0-setup.exe"));
            assert_eq!(
                e.zip_url.as_deref(),
                Some(url("AtlasTerm-0.3.0.zip").as_str())
            );
        }

        #[test]
        fn windows_object_msi_then_zip() {
            let bytes = feed(
                json!({ "version": "1.0", "windows": { "msi": url("a.msi"), "zip": url("a.zip") } }),
            );
            let e = UpdateManifest::entry(&bytes, "atlasterm").unwrap();
            assert_eq!(e.download_url, url("a.msi"));
            assert_eq!(e.version.to_string(), "1.0", "falls back to app version");

            let bytes = feed(json!({ "version": "1.0", "windows": { "zip": url("a.zip") } }));
            let e = UpdateManifest::entry(&bytes, "atlasterm").unwrap();
            assert_eq!(e.download_url, url("a.zip"));
            assert_eq!(
                e.zip_url, None,
                "zip_url omitted when it equals download_url"
            );
        }

        #[test]
        fn windows_string_url() {
            let bytes = feed(
                json!({ "version": "1.1", "released": "2026-01-02", "windows": url("s.exe"), "exe": url("flat.exe") }),
            );
            let e = UpdateManifest::entry(&bytes, "atlasterm").unwrap();
            assert_eq!(e.download_url, url("s.exe"));
            assert_eq!(e.version.to_string(), "1.1");
            assert_eq!(e.released.as_deref(), Some("2026-01-02"));
        }

        #[test]
        fn flat_exe_msi_win_zip_fallbacks() {
            let bytes = feed(
                json!({ "version": "1.2", "dmg": DMG, "exe": url("f.exe"), "msi": url("f.msi"), "win_zip": url("f.zip") }),
            );
            let e = UpdateManifest::entry(&bytes, "atlasterm").unwrap();
            assert_eq!(e.download_url, url("f.exe"));
            assert_eq!(e.zip_url.as_deref(), Some(url("f.zip").as_str()));

            let bytes =
                feed(json!({ "version": "1.2", "msi": url("f.msi"), "win_zip": url("f.zip") }));
            assert_eq!(
                UpdateManifest::entry(&bytes, "atlasterm")
                    .unwrap()
                    .download_url,
                url("f.msi")
            );

            let bytes = feed(json!({ "version": "1.2", "win_zip": url("f.zip") }));
            let e = UpdateManifest::entry(&bytes, "atlasterm").unwrap();
            assert_eq!(e.download_url, url("f.zip"));
            assert_eq!(e.zip_url, None);
        }

        #[test]
        fn unknown_keys_and_apps_ignored() {
            let bytes = json!({
                "schema": 1,
                "generated": "whatever",
                "apps": {
                    "atlastext": { "foo": [1, 2] },
                    "atlasterm": { "version": "1.0", "exe": url("x.exe"), "future": { "a": 1 } }
                }
            })
            .to_string()
            .into_bytes();
            assert_eq!(
                UpdateManifest::entry(&bytes, "atlasterm")
                    .unwrap()
                    .download_url,
                url("x.exe")
            );
        }

        #[test]
        fn schema_zero_or_missing_apps_slug() {
            let ok = json!({ "schema": 0, "apps": { "atlasterm": { "version": "1.0", "exe": url("x.exe") } } })
                .to_string();
            assert!(UpdateManifest::entry(ok.as_bytes(), "atlasterm").is_some());
            assert!(
                UpdateManifest::entry(ok.as_bytes(), "nope").is_none(),
                "missing slug"
            );
        }

        #[test]
        fn rejections() {
            let app = json!({ "version": "1.0", "exe": url("x.exe") });
            for schema in [json!(2), json!(true), json!(1.5), json!("1"), Value::Null] {
                let bytes = json!({ "schema": schema, "apps": { "atlasterm": app } }).to_string();
                assert!(
                    UpdateManifest::entry(bytes.as_bytes(), "atlasterm").is_none(),
                    "schema {schema} must be rejected"
                );
            }
            let no_schema = json!({ "apps": { "atlasterm": app } }).to_string();
            assert!(UpdateManifest::entry(no_schema.as_bytes(), "atlasterm").is_none());

            assert!(
                UpdateManifest::entry(b"{ nope", "atlasterm").is_none(),
                "invalid JSON"
            );
            assert!(
                UpdateManifest::entry(b"[1]", "atlasterm").is_none(),
                "not an object"
            );

            // Over 64 KB, even though the JSON itself is valid.
            let mut big = json!({ "schema": 1, "apps": { "atlasterm": app } });
            big["padding"] = Value::String("x".repeat(70_000));
            let big = big.to_string();
            assert!(big.len() > 65_536);
            assert!(
                UpdateManifest::entry(big.as_bytes(), "atlasterm").is_none(),
                "over 64 KB"
            );
        }

        #[test]
        fn integral_float_schema_is_accepted() {
            let bytes = json!({ "schema": 1.0, "apps": { "atlasterm": { "version": "1.0", "exe": url("x.exe") } } })
                .to_string();
            assert!(UpdateManifest::entry(bytes.as_bytes(), "atlasterm").is_some());
        }
    }

    mod policy {
        use atlasterm_core::update::UpdatePolicy;

        #[test]
        fn accepts_suite_download() {
            assert!(UpdatePolicy::is_allowed_download(
                "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/x.exe"
            ));
            assert!(UpdatePolicy::is_allowed_download(
                "HTTPS://GitHub.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/x.exe"
            ));
        }

        #[test]
        fn rejects_everything_else() {
            for bad in [
                "http://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/x.exe",
                "https://evil@github.com/dogbewX/AtlasSuite/raw/main/x.exe",
                "https://github.com:443/dogbewX/AtlasSuite/raw/main/x.exe",
                "https://github.com/other/AtlasSuite/raw/main/x.exe",
                "https://raw.githubusercontent.com/dogbewX/AtlasSuite/main/x.exe",
                "https://github.com/dogbewX/AtlasSuite/raw/main\\x.exe",
                "https://github.com/dogbewX/AtlasSuite/raw/main/x y.exe",
                "https://github.com/dogbewX/AtlasSuite/raw/main/x\n.exe",
                "https://github.com/dogbewX/AtlasSuite",
                "https://github.com.evil.com/dogbewX/AtlasSuite/x.exe",
                "https://github.com/dogbewX/AtlasSuiteX/x.exe",
                "ftp://github.com/dogbewX/AtlasSuite/x.exe",
                "",
            ] {
                assert!(
                    !UpdatePolicy::is_allowed_download(bad),
                    "{bad:?} must be rejected"
                );
            }
        }
    }

    mod checker {
        use crate::support::*;
        use atlasterm_core::update::{UpdateChecker, UpdateOutcome, UpdateTrigger};

        fn run(c: &mut UpdateChecker, trigger: UpdateTrigger) -> UpdateOutcome {
            c.check(trigger)
        }

        fn is_dialog(o: &UpdateOutcome, version: &str) -> bool {
            matches!(o, UpdateOutcome::Dialog(info) if info.version.to_string() == version)
        }
        fn is_banner(o: &UpdateOutcome, version: &str) -> bool {
            matches!(o, UpdateOutcome::Banner(info) if info.version.to_string() == version)
        }

        #[test]
        fn constants() {
            use atlasterm_core::update::{FAILURE_BACKOFF_SECS, INTERVAL_SECS, LAUNCH_DELAY_SECS};
            assert_eq!(LAUNCH_DELAY_SECS.to_string(), "5");
            assert_eq!(INTERVAL_SECS.to_string(), "86400");
            assert_eq!(FAILURE_BACKOFF_SECS.to_string(), "3600");
        }

        #[test]
        fn launch_not_checked_in_debug_build_or_when_preference_off() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.2.0"))));
            let clock = FakeClock::at(T0);

            let state = FakeState::new(true, None, None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", true);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Launch),
                UpdateOutcome::NotChecked
            ));

            let state = FakeState::new(false, None, None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Launch),
                UpdateOutcome::NotChecked
            ));
            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::NotChecked
            ));
            assert_eq!(fetcher.calls(), 0);

            // Manual always runs, even in debug with the preference off.
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", true);
            assert!(is_dialog(&run(&mut c, UpdateTrigger::Manual), "1.2.0"));
            assert_eq!(fetcher.calls(), 1);
        }

        #[test]
        fn available_update_presentation_per_trigger() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.2.0"))));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);

            let launch = run(&mut c, UpdateTrigger::Launch);
            assert!(is_dialog(&launch, "1.2.0"));
            if let UpdateOutcome::Dialog(info) = &launch {
                assert_eq!(info.current.to_string(), "1.0.0");
                assert_eq!(info.download_url, WIN_INSTALLER);
                assert_eq!(info.released.as_deref(), Some("2026-12-01"));
            }
            assert_eq!(state.last(), Some(T0));
            assert_eq!(fetcher.urls.lock().unwrap()[0], FEED);

            clock.set(T0 + DAY);
            assert!(is_banner(&run(&mut c, UpdateTrigger::Scheduled), "1.2.0"));
            assert_eq!(state.last(), Some(T0 + DAY));

            assert!(is_dialog(&run(&mut c, UpdateTrigger::Manual), "1.2.0"));
        }

        #[test]
        fn scheduled_due_after_24h_only() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.2.0"))));
            let clock = FakeClock::at(T0 + 23.0 * HOUR);
            let state = FakeState::new(true, None, Some(T0));
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);

            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::NotChecked
            ));
            assert_eq!(fetcher.calls(), 0);
            assert_eq!(state.last(), Some(T0));

            clock.set(T0 + 24.0 * HOUR);
            assert!(is_banner(&run(&mut c, UpdateTrigger::Scheduled), "1.2.0"));
            assert_eq!(fetcher.calls(), 1);
        }

        #[test]
        fn scheduled_due_when_never_checked() {
            let fetcher = FakeFetcher::new(Ok((404, Vec::new())));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::UpToDate
            ));
            assert_eq!(fetcher.calls(), 1);
        }

        #[test]
        fn scheduled_backs_off_one_hour_after_failure() {
            let fetcher = FakeFetcher::new(Err("offline".into()));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);

            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::Failed
            ));
            assert_eq!(fetcher.calls(), 1);
            fetcher.set(Ok((200, feed_with_windows("1.2.0"))));

            clock.set(T0 + 30.0 * 60.0);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::NotChecked
            ));
            assert_eq!(fetcher.calls(), 1, "no fetch during backoff");

            clock.set(T0 + 61.0 * 60.0);
            assert!(is_banner(&run(&mut c, UpdateTrigger::Scheduled), "1.2.0"));
            assert_eq!(fetcher.calls(), 2);
        }

        #[test]
        fn skipped_version_suppresses_automatic_triggers_only() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.2.0"))));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, Some("1.2.0"), None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);

            assert!(matches!(
                run(&mut c, UpdateTrigger::Launch),
                UpdateOutcome::UpToDate
            ));
            clock.set(T0 + DAY);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::UpToDate
            ));
            assert!(is_dialog(&run(&mut c, UpdateTrigger::Manual), "1.2.0"));
        }

        #[test]
        fn newer_than_skipped_is_offered() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.2.0"))));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, Some("1.1.0"), None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);
            assert!(is_dialog(&run(&mut c, UpdateTrigger::Launch), "1.2.0"));
        }

        #[test]
        fn not_newer_or_disallowed_url_is_up_to_date() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.0.0"))));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, None);
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Manual),
                UpdateOutcome::UpToDate
            ));
            assert_eq!(state.last(), Some(T0));

            let evil = serde_json::json!({ "schema": 1, "apps": { "atlasterm": {
                "version": "5.0", "exe": "https://evil.example.com/AtlasTerm.exe" } } })
            .to_string()
            .into_bytes();
            fetcher.set(Ok((200, evil)));
            assert!(matches!(
                run(&mut c, UpdateTrigger::Manual),
                UpdateOutcome::UpToDate
            ));

            // 200 with a mac-only entry is "no update" on Windows.
            let mac_only = serde_json::json!({ "schema": 1, "apps": { "atlasterm": {
                "version": "9.0", "dmg": "https://github.com/dogbewX/AtlasSuite/raw/main/x.dmg" } } })
            .to_string()
            .into_bytes();
            fetcher.set(Ok((200, mac_only)));
            assert!(matches!(
                run(&mut c, UpdateTrigger::Manual),
                UpdateOutcome::UpToDate
            ));
        }

        #[test]
        fn http_404_is_up_to_date_and_sets_last_check() {
            let fetcher = FakeFetcher::new(Ok((404, b"Not Found".to_vec())));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, Some(T0 - 2.0 * DAY));
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Launch),
                UpdateOutcome::UpToDate
            ));
            assert_eq!(state.last(), Some(T0));
        }

        #[test]
        fn http_500_or_fetch_error_fails_without_touching_last_check() {
            let fetcher = FakeFetcher::new(Ok((500, Vec::new())));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, Some(T0 - 2.0 * DAY));
            let mut c = checker(&fetcher, &clock, &state, "1.0.0", false);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Manual),
                UpdateOutcome::Failed
            ));
            assert_eq!(state.last(), Some(T0 - 2.0 * DAY));

            fetcher.set(Err("dns".into()));
            assert!(matches!(
                run(&mut c, UpdateTrigger::Launch),
                UpdateOutcome::Failed
            ));
            assert_eq!(state.last(), Some(T0 - 2.0 * DAY));
        }

        #[test]
        fn uncomparable_current_version() {
            let fetcher = FakeFetcher::new(Ok((200, feed_with_windows("1.2.0"))));
            let clock = FakeClock::at(T0);
            let state = FakeState::new(true, None, None);
            let mut c = checker(&fetcher, &clock, &state, "dev-build", false);
            assert!(matches!(
                run(&mut c, UpdateTrigger::Manual),
                UpdateOutcome::Failed
            ));
            assert!(matches!(
                run(&mut c, UpdateTrigger::Launch),
                UpdateOutcome::NotChecked
            ));
            assert!(matches!(
                run(&mut c, UpdateTrigger::Scheduled),
                UpdateOutcome::NotChecked
            ));
        }
    }
}
