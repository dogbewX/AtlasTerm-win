//! WinHTTP-backed [`UpdateFetcher`] for the AtlasSuite update notice.
//!
//! Sends one synchronous `GET` with user agent `AtlasTerm/<VERSION>`, 15 s resolve / connect /
//! send / receive timeouts, cookies disabled, no cache (`WINHTTP_FLAG_REFRESH`), no extra headers
//! and HTTPS-to-HTTP redirects refused. Reads at most [`MAX_READ_BYTES`] so the caller can tell
//! an over-64 KB body apart from a valid manifest.

use atlasterm_core::update::UpdateFetcher;

/// Upper bound on bytes read from a response: one more than the 64 KB manifest cap.
pub const MAX_READ_BYTES: usize = 65_537;

/// Per-phase WinHTTP timeout (resolve, connect, send, receive), in milliseconds.
pub const TIMEOUT_MS: i32 = 15_000;

/// The `User-Agent` sent with every request.
pub fn user_agent() -> String {
    format!("AtlasTerm/{}", env!("CARGO_PKG_VERSION"))
}

/// Fetches update feeds through WinHTTP.
#[derive(Debug, Default, Clone, Copy)]
pub struct WinHttpFetcher;

impl WinHttpFetcher {
    pub fn new() -> Self {
        Self
    }
}

impl UpdateFetcher for WinHttpFetcher {
    fn fetch(&self, url: &str) -> Result<(u16, Vec<u8>), String> {
        imp::fetch(url)
    }
}

#[cfg(windows)]
mod imp {
    use super::{user_agent, MAX_READ_BYTES, TIMEOUT_MS};
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_INTERNET_SCHEME_HTTP,
        WINHTTP_INTERNET_SCHEME_HTTPS, URL_COMPONENTS,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_REFRESH,
        WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DISABLE_FEATURE,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    /// Closes a WinHTTP handle on drop.
    struct Handle(*mut c_void);

    impl Handle {
        fn new(raw: *mut c_void, what: &str) -> Result<Self, String> {
            if raw.is_null() {
                Err(format!("{what} failed: {}", windows::core::Error::from_win32()))
            } else {
                Ok(Self(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from WinHTTP, is non-null, and is closed exactly once.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set_u32_option(handle: &Handle, option: u32, value: u32) -> Result<(), String> {
        let bytes = value.to_ne_bytes();
        // SAFETY: valid handle; the buffer is a DWORD as the option requires.
        unsafe { WinHttpSetOption(Some(handle.0 as *const c_void), option, Some(&bytes)) }
            .map_err(|e| format!("WinHttpSetOption({option}) failed: {e}"))
    }

    pub(super) fn fetch(url: &str) -> Result<(u16, Vec<u8>), String> {
        let url_w: Vec<u16> = url.encode_utf16().collect();
        if url_w.is_empty() {
            return Err("empty URL".to_string());
        }

        // Crack the URL: ask WinHTTP for pointers into `url_w` by passing non-zero lengths.
        let mut parts = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            dwSchemeLength: u32::MAX,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            dwExtraInfoLength: u32::MAX,
            ..Default::default()
        };
        // SAFETY: `url_w` outlives every pointer WinHTTP writes into `parts`.
        unsafe { WinHttpCrackUrl(&url_w, 0, &mut parts) }
            .map_err(|e| format!("invalid URL: {e}"))?;
        if parts.lpszHostName.is_null() || parts.dwHostNameLength == 0 {
            return Err("URL has no host".to_string());
        }
        // WinHttpCrackUrl accepts other schemes (e.g. ftp); only http/https may be fetched.
        if parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTP
            && parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTPS
        {
            return Err("unsupported URL scheme".to_string());
        }
        let secure = parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
        // SAFETY: WinHTTP returned (pointer, length) pairs into `url_w`.
        let slice = |ptr: windows::core::PWSTR, len: u32| -> Vec<u16> {
            if ptr.is_null() || len == 0 {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(ptr.0, len as usize) }.to_vec()
            }
        };
        let mut host = slice(parts.lpszHostName, parts.dwHostNameLength);
        host.push(0);
        let mut object = slice(parts.lpszUrlPath, parts.dwUrlPathLength);
        object.extend(slice(parts.lpszExtraInfo, parts.dwExtraInfoLength));
        if object.is_empty() {
            object.push(u16::from(b'/'));
        }
        object.push(0);

        let agent = wide(&user_agent());
        let get = wide("GET");

        // SAFETY: all strings are NUL-terminated and outlive the calls; handles are checked.
        unsafe {
            let session = Handle::new(
                WinHttpOpen(
                    PCWSTR(agent.as_ptr()),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                ),
                "WinHttpOpen",
            )?;
            WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)
                .map_err(|e| format!("WinHttpSetTimeouts failed: {e}"))?;
            set_u32_option(
                &session,
                WINHTTP_OPTION_REDIRECT_POLICY,
                WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
            )?;

            let connect = Handle::new(
                WinHttpConnect(session.0, PCWSTR(host.as_ptr()), parts.nPort, 0),
                "WinHttpConnect",
            )?;

            let mut flags = WINHTTP_FLAG_REFRESH;
            if secure {
                flags = WINHTTP_OPEN_REQUEST_FLAGS(flags.0 | WINHTTP_FLAG_SECURE.0);
            }
            let request = Handle::new(
                WinHttpOpenRequest(
                    connect.0,
                    PCWSTR(get.as_ptr()),
                    PCWSTR(object.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    std::ptr::null(),
                    flags,
                ),
                "WinHttpOpenRequest",
            )?;
            set_u32_option(&request, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES)?;

            WinHttpSendRequest(request.0, None, None, 0, 0, 0)
                .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

            let mut status: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;
            let status = u16::try_from(status).map_err(|_| format!("bad HTTP status {status}"))?;

            let mut body = Vec::new();
            let mut chunk = [0u8; 8192];
            while body.len() < MAX_READ_BYTES {
                let want = chunk.len().min(MAX_READ_BYTES - body.len()) as u32;
                let mut read: u32 = 0;
                WinHttpReadData(request.0, chunk.as_mut_ptr() as *mut c_void, want, &mut read)
                    .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..read as usize]);
            }
            Ok((status, body))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn fetch(_url: &str) -> Result<(u16, Vec<u8>), String> {
        Err("WinHTTP is only available on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_names_app_and_version() {
        assert_eq!(user_agent(), format!("AtlasTerm/{}", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn read_cap_detects_over_64kb() {
        assert_eq!(MAX_READ_BYTES, atlasterm_core::update::MAX_MANIFEST_BYTES + 1);
    }

    #[test]
    fn invalid_url_is_an_error() {
        assert!(WinHttpFetcher::new().fetch("").is_err());
        assert!(WinHttpFetcher::new().fetch("not a url").is_err());
    }
}
