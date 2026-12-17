//! Native Win32 system clipboard (`CF_UNICODETEXT`) plus an in-process X11-style
//! selection buffer for copy-on-select and middle-click / `Alt+Shift+V` paste.

use anyhow::{anyhow, Context, Result};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

/// Standard clipboard format id for NUL-terminated UTF-16 text.
const CF_UNICODETEXT: u32 = 13;
const OPEN_ATTEMPTS: u32 = 10;
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(10);

/// Encodes UTF-8 text as NUL-terminated UTF-16 (the `CF_UNICODETEXT` layout).
pub fn utf8_to_utf16z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decodes UTF-16 up to the first NUL (or the end of `units`), replacing unpaired
/// surrogates with U+FFFD.
pub fn utf16z_to_utf8(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Closes the clipboard when dropped so every exit path releases it.
struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self> {
        let mut last_err = None;
        for _ in 0..OPEN_ATTEMPTS {
            // SAFETY: no owner window; paired with `CloseClipboard` in `Drop`.
            match unsafe { OpenClipboard(HWND::default()) } {
                Ok(()) => return Ok(Self),
                Err(err) => last_err = Some(err),
            }
            std::thread::sleep(OPEN_RETRY_DELAY);
        }
        Err(anyhow!(
            "OpenClipboard failed: {}",
            last_err.map(|e| e.to_string()).unwrap_or_default()
        ))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: the clipboard was opened by `ClipboardGuard::open`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Reads `CF_UNICODETEXT` from the system clipboard; empty when it holds no text.
pub fn read_text() -> Result<String> {
    let _guard = ClipboardGuard::open()?;
    // SAFETY: the clipboard is open; the global memory is locked only while read.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return Ok(String::new());
        }
        let handle = GetClipboardData(CF_UNICODETEXT).context("GetClipboardData failed")?;
        let hglobal = HGLOBAL(handle.0);
        let ptr = GlobalLock(hglobal) as *const u16;
        if ptr.is_null() {
            return Err(anyhow!("GlobalLock failed on clipboard data"));
        }
        let units = GlobalSize(hglobal) / std::mem::size_of::<u16>();
        let text = utf16z_to_utf8(std::slice::from_raw_parts(ptr, units));
        let _ = GlobalUnlock(hglobal);
        Ok(text)
    }
}

/// Replaces the system clipboard contents with `text` as `CF_UNICODETEXT`.
pub fn write_text(text: &str) -> Result<()> {
    let wide = utf8_to_utf16z(text);
    let bytes = wide.len() * std::mem::size_of::<u16>();
    let _guard = ClipboardGuard::open()?;
    // SAFETY: the clipboard is open; the allocation is sized for `wide` and ownership
    // passes to the system only when `SetClipboardData` succeeds.
    unsafe {
        EmptyClipboard().context("EmptyClipboard failed")?;
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes).context("GlobalAlloc failed")?;
        let ptr = GlobalLock(hglobal) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hglobal);
            return Err(anyhow!("GlobalLock failed on clipboard allocation"));
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hglobal);
        if let Err(err) = SetClipboardData(CF_UNICODETEXT, HANDLE(hglobal.0)) {
            let _ = GlobalFree(hglobal);
            return Err(err).context("SetClipboardData failed");
        }
    }
    Ok(())
}

/// Thread-safe in-process selection buffer (X11 `PRIMARY` semantics): selecting text
/// copies it here, and middle-click / `Alt+Shift+V` pastes it without touching the
/// system clipboard.
#[derive(Debug, Clone, Default)]
pub struct SelectionBuffer {
    inner: Arc<Mutex<String>>,
}

impl SelectionBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the buffer with the latest selection.
    pub fn set(&self, text: impl Into<String>) {
        *self.lock() = text.into();
    }

    /// Returns the current selection text (empty when nothing is selected).
    pub fn get(&self) -> String {
        self.lock().clone()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, String> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_round_trip_handles_bmp_and_non_bmp_text() {
        let text = "plain ASCII, accents éü, CJK 漢字, emoji 🦀👩‍💻, math 𝔸";
        let wide = utf8_to_utf16z(text);
        assert_eq!(wide.last(), Some(&0));
        assert_eq!(wide.len(), text.encode_utf16().count() + 1);
        assert_eq!(utf16z_to_utf8(&wide), text);
        // 🦀 is a surrogate pair.
        assert_eq!(utf8_to_utf16z("🦀"), vec![0xD83E, 0xDD80, 0]);
    }

    #[test]
    fn utf16_decode_stops_at_first_nul_and_tolerates_missing_terminator() {
        assert_eq!(utf16z_to_utf8(&[0x61, 0x62, 0, 0x63]), "ab");
        assert_eq!(utf16z_to_utf8(&[0x61, 0x62]), "ab");
        assert_eq!(utf16z_to_utf8(&[0]), "");
        assert_eq!(utf16z_to_utf8(&[]), "");
        assert_eq!(utf16z_to_utf8(&[0xD83E, 0x61, 0]), "\u{FFFD}a");
        assert_eq!(utf8_to_utf16z(""), vec![0]);
    }

    #[test]
    fn selection_buffer_set_get_clear_and_shared_clones() {
        let buffer = SelectionBuffer::new();
        assert!(buffer.is_empty());
        assert_eq!(buffer.get(), "");

        buffer.set("first");
        let clone = buffer.clone();
        assert_eq!(clone.get(), "first");

        clone.set(String::from("second 🦀"));
        assert_eq!(buffer.get(), "second 🦀");
        assert!(!buffer.is_empty());

        buffer.clear();
        assert!(clone.is_empty());
        assert_eq!(clone.get(), "");
    }

    #[test]
    fn selection_buffer_is_usable_across_threads() {
        let buffer = SelectionBuffer::new();
        let writer = buffer.clone();
        std::thread::spawn(move || writer.set("from thread"))
            .join()
            .unwrap();
        assert_eq!(buffer.get(), "from thread");
    }

    #[test]
    fn system_clipboard_write_then_read_round_trips() {
        static CLIPBOARD_TEST_LOCK: Mutex<()> = Mutex::new(());
        let _serial = CLIPBOARD_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let previous = read_text().ok();
        let text = "AtlasTerm clipboard ✓ 🦀\r\nsecond line";
        write_text(text).expect("clipboard write should succeed");
        let read = read_text().expect("clipboard read should succeed");
        if let Some(previous) = previous {
            let _ = write_text(&previous);
        }
        assert_eq!(read, text);
    }
}
