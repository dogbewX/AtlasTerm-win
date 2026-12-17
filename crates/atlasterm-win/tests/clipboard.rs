//! Acceptance tests for `atlasterm_win::clipboard` (spec 07 §3, job 049 criterion 4).
//!
//! * `SelectionBuffer`: X11-style copy-on-select buffer shared through `Arc<Mutex<String>>`.
//! * Real Win32 clipboard `write_text` / `read_text` round-trips over `CF_UNICODETEXT`, including
//!   non-BMP (surrogate pair) text. Those tests are serialized and restore the prior clipboard text.
//!
//! Return types of `read_text`/`write_text`/`get` are accepted in any of the natural shapes
//! (`String`, `Option<String>`, `Result<..>`) through the small adapter traits below.
//! Tests live in a `clipboard` module so `cargo test -p atlasterm-win clipboard` selects them.

mod clipboard {
    use std::sync::{Mutex, MutexGuard};
    use std::time::Duration;

    use atlasterm_win::clipboard::{read_text, write_text, SelectionBuffer};

    /// Normalizes a text-returning API (`String`, `Option<String>`, `Result<_, _>`) to `Option<String>`.
    trait TextOutcome {
        fn into_text(self) -> Option<String>;
    }

    impl TextOutcome for String {
        fn into_text(self) -> Option<String> {
            Some(self)
        }
    }

    impl TextOutcome for Option<String> {
        fn into_text(self) -> Option<String> {
            self
        }
    }

    impl<T: TextOutcome, E: std::fmt::Debug> TextOutcome for Result<T, E> {
        fn into_text(self) -> Option<String> {
            self.ok().and_then(TextOutcome::into_text)
        }
    }

    /// Normalizes a write API (`()`, `bool`, `Result<_, _>`) to success / error description.
    trait WriteOutcome {
        fn outcome(self) -> Result<(), String>;
    }

    impl WriteOutcome for () {
        fn outcome(self) -> Result<(), String> {
            Ok(())
        }
    }

    impl WriteOutcome for bool {
        fn outcome(self) -> Result<(), String> {
            if self {
                Ok(())
            } else {
                Err("write_text returned false".into())
            }
        }
    }

    impl<T, E: std::fmt::Debug> WriteOutcome for Result<T, E> {
        fn outcome(self) -> Result<(), String> {
            self.map(|_| ()).map_err(|e| format!("{e:?}"))
        }
    }

    // ------------------------------------------------------------------ SelectionBuffer

    fn buffered(buf: &SelectionBuffer) -> String {
        buf.get().into_text().unwrap_or_default()
    }

    #[test]
    fn selection_buffer_starts_empty() {
        let buf = SelectionBuffer::new();
        assert_eq!(buffered(&buf), "");
    }

    #[test]
    #[allow(unused_mut)]
    fn selection_buffer_set_get_overwrite_clear() {
        let mut buf = SelectionBuffer::new();
        buf.set("first selection");
        assert_eq!(buffered(&buf), "first selection");
        buf.set("second\nline");
        assert_eq!(buffered(&buf), "second\nline", "set replaces, never appends");
        buf.clear();
        assert_eq!(buffered(&buf), "");
    }

    #[test]
    #[allow(unused_mut)]
    fn selection_buffer_holds_non_bmp_text() {
        let mut buf = SelectionBuffer::new();
        let text = "emoji \u{1f600} clef \u{1d11e} cjk \u{4e2d}\u{6587} accent \u{e9}";
        buf.set(text);
        assert_eq!(buffered(&buf), text);
    }

    #[test]
    #[allow(unused_mut)]
    fn selection_buffer_clones_share_state_across_threads() {
        let mut buf = SelectionBuffer::new();
        let other = buf.clone();
        std::thread::spawn(move || {
            #[allow(unused_mut)]
            let mut other = other;
            other.set("from another thread");
        })
        .join()
        .unwrap();
        assert_eq!(buffered(&buf), "from another thread", "clones share one Arc<Mutex<String>>");
        buf.clear();
        let fresh = buf.clone();
        assert_eq!(buffered(&fresh), "");
    }

    // ------------------------------------------------------------------ Win32 clipboard

    static CLIPBOARD_SERIAL: Mutex<()> = Mutex::new(());

    /// Serializes clipboard access and restores the pre-test clipboard text afterwards.
    struct ClipboardGuard {
        _lock: MutexGuard<'static, ()>,
        previous: Option<String>,
    }

    impl ClipboardGuard {
        fn take() -> Self {
            let lock = CLIPBOARD_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
            Self { _lock: lock, previous: read_text().into_text() }
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            if let Some(previous) = self.previous.take() {
                let _ = write_with_retry(&previous);
            }
        }
    }

    /// Another process can briefly own the clipboard; retry a few times before failing.
    fn write_with_retry(text: &str) -> Result<(), String> {
        let mut last = Err(String::new());
        for _ in 0..10 {
            last = write_text(text).outcome();
            if last.is_ok() {
                return last;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        last
    }

    fn read_with_retry() -> Option<String> {
        for _ in 0..10 {
            if let Some(text) = read_text().into_text() {
                return Some(text);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    fn round_trip(text: &str) {
        write_with_retry(text).unwrap_or_else(|e| panic!("write_text({text:?}) failed: {e}"));
        let back = read_with_retry().expect("read_text should return the text just written");
        assert_eq!(back, text, "clipboard round-trip must be lossless");
    }

    #[test]
    fn system_clipboard_round_trips_ascii() {
        let _guard = ClipboardGuard::take();
        round_trip("atlasterm clipboard ascii round-trip");
    }

    #[test]
    fn system_clipboard_round_trips_non_bmp_and_cjk() {
        let _guard = ClipboardGuard::take();
        round_trip("grin \u{1f600} clef \u{1d11e} cjk \u{4e2d}\u{6587} \u{e9}\u{e8} \u{20ac}");
    }

    #[test]
    fn system_clipboard_round_trips_multiline_and_tabs() {
        let _guard = ClipboardGuard::take();
        round_trip("line one\r\n\tindented two\r\nthree");
    }

    #[test]
    fn system_clipboard_write_replaces_previous_text() {
        let _guard = ClipboardGuard::take();
        round_trip("a much longer first clipboard value that should be fully replaced");
        round_trip("short");
    }
}
