//! Spec 04 Requirement 17: `PaneSpawnRequest.output_limit_kb` is optional over IPC.

use atlasterm_app_lib::pane_host::PaneSpawnRequest;

#[test]
fn output_limit_kb_defaults_to_none() {
    let req: PaneSpawnRequest =
        serde_json::from_str(r#"{"paneId":null,"shell":null,"cwd":null,"cols":80,"rows":24}"#)
            .expect("decode without outputLimitKb");
    assert_eq!(req.output_limit_kb, None);
}

#[test]
fn output_limit_kb_decodes_from_camel_case() {
    let req: PaneSpawnRequest = serde_json::from_str(
        r#"{"paneId":null,"shell":null,"cwd":null,"cols":80,"rows":24,"outputLimitKb":128}"#,
    )
    .expect("decode with outputLimitKb");
    assert_eq!(req.output_limit_kb, Some(128));
}
