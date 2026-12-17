//! Windows `ToastGeneric` toast XML.

/// Builds a silent foreground-activated toast; the app plays its own audio cue.
pub fn toast_xml(title: &str, body: Option<&str>, launch: &str) -> String {
    let mut xml = format!(
        "<toast launch=\"{}\" activationType=\"foreground\"><visual><binding template=\"ToastGeneric\"><text>{}</text>",
        escape(launch),
        escape(title)
    );
    if let Some(body) = body.filter(|b| !b.is_empty()) {
        xml.push_str("<text>");
        xml.push_str(&escape(body));
        xml.push_str("</text>");
    }
    xml.push_str("</binding></visual><audio silent=\"true\"/></toast>");
    xml
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_xml_escapes_title_and_launch() {
        let xml = toast_xml("a<b & \"c\"", None, "w1:p'1");
        assert!(xml.contains("<text>a&lt;b &amp; &quot;c&quot;</text>"));
        assert!(xml.contains("launch=\"w1:p&apos;1\""));
        assert!(xml.contains("activationType=\"foreground\""));
        assert!(xml.contains("<audio silent=\"true\"/>"));
        assert_eq!(xml.matches("<text>").count(), 1);
    }

    #[test]
    fn toast_xml_adds_escaped_body_text() {
        let xml = toast_xml("T", Some("x > y"), "p");
        assert!(xml.contains("template=\"ToastGeneric\""));
        assert!(xml.contains("<text>T</text><text>x &gt; y</text>"));
    }
}
