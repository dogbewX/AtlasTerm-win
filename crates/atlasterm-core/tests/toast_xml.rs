//! Acceptance tests for `notify::toast_xml` (spec 05, requirement A.5, criterion 4).
//!
//! Run with `cargo test -p atlasterm-core toast_xml`.

mod toast_xml {
    use atlasterm_core::notify::toast_xml::toast_xml;

    #[test]
    fn toast_xml_escapes_title_and_launch() {
        let xml = toast_xml("a<b & \"c\"", None, "w1:p'1");
        assert!(xml.contains("a&lt;b &amp; &quot;c&quot;"), "title escaped: {xml}");
        assert!(xml.contains("w1:p&apos;1"), "launch escaped: {xml}");
        assert!(!xml.contains("a<b"), "raw title leaked: {xml}");
        assert!(!xml.contains("p'1"), "raw launch leaked: {xml}");
        assert!(xml.contains("<audio silent=\"true\"/>"), "silent audio: {xml}");
    }

    #[test]
    fn toast_xml_escapes_body_and_gt() {
        let xml = toast_xml("t", Some("x > y & 'z' <w> \"q\""), "l");
        assert!(
            xml.contains("x &gt; y &amp; &apos;z&apos; &lt;w&gt; &quot;q&quot;"),
            "body escaped: {xml}"
        );
    }

    #[test]
    fn toast_xml_structure_with_body() {
        let xml = toast_xml("Claude Code needs you", Some("Backend · Approve?"), "pane:abc");
        assert!(xml.contains("<toast"), "{xml}");
        assert!(xml.contains("launch=\"pane:abc\""), "{xml}");
        assert!(xml.contains("activationType=\"foreground\""), "{xml}");
        assert!(xml.contains("ToastGeneric"), "{xml}");
        assert_eq!(xml.matches("<text").count(), 2, "title + body texts: {xml}");
        let title_at = xml.find("Claude Code needs you").expect("title present");
        let body_at = xml.find("Backend · Approve?").expect("body present");
        assert!(title_at < body_at, "title precedes body: {xml}");
        assert!(xml.contains("<audio silent=\"true\"/>"), "{xml}");
        assert!(xml.trim_end().ends_with("</toast>"), "{xml}");
    }

    #[test]
    fn toast_xml_without_body_has_one_text() {
        let xml = toast_xml("Codex finished", None, "x");
        assert_eq!(xml.matches("<text").count(), 1, "title only: {xml}");
        assert!(xml.contains("Codex finished"), "{xml}");
        assert!(xml.contains("<audio silent=\"true\"/>"), "{xml}");
    }
}
