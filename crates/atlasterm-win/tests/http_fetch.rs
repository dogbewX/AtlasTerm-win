//! Acceptance tests for `atlasterm_win::http_fetch::WinHttpFetcher`, the WinHTTP-backed
//! `atlasterm_core::update::UpdateFetcher` used by the update checker.
//!
//! Every test talks to a one-shot plain-HTTP server bound to `127.0.0.1` on an ephemeral port, so
//! nothing here needs the network. (Debug builds allow `http://127.0.0.1` feed overrides, so the
//! fetcher must speak plain HTTP to loopback as well as HTTPS.) Tests live in an `http_fetch`
//! module so `cargo test -p atlasterm-win http_fetch` selects them.

mod http_fetch {
    use atlasterm_core::update::UpdateFetcher;
    use atlasterm_win::http_fetch::WinHttpFetcher;

    /// Largest body the fetcher may return: one byte past the 64 KB manifest cap.
    const READ_CAP: usize = 65_537;

    fn fetcher() -> WinHttpFetcher {
        WinHttpFetcher::new()
    }

    #[test]
    fn is_usable_as_a_boxed_update_fetcher() {
        // UpdateService stores the fetcher behind the core trait object; it must be Send + Sync.
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<WinHttpFetcher>();
        let boxed: Box<dyn UpdateFetcher> = Box::new(fetcher());
        drop(boxed);
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_stub_returns_err() {
        assert!(fetcher().fetch("https://raw.githubusercontent.com/x/y/main/versions.json").is_err());
    }

    #[cfg(windows)]
    mod windows_only {
        use super::*;
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        use std::thread::{self, JoinHandle};
        use std::time::{Duration, Instant};

        /// Reads one HTTP request head (up to the blank line) from `stream`.
        fn read_request_head(stream: &mut TcpStream) -> String {
            stream.set_read_timeout(Some(Duration::from_secs(20))).ok();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
                if buf.len() > 64 * 1024 {
                    break;
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        }

        /// Starts a server that answers exactly one request with `response` (raw bytes) and
        /// returns the base URL plus a handle yielding the raw request head it received.
        fn one_shot_server(response: Vec<u8>) -> (String, JoinHandle<String>) {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let port = listener.local_addr().unwrap().port();
            let handle = thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept");
                let head = read_request_head(&mut stream);
                // The client may stop reading early (body cap); ignore write/reset errors.
                let _ = stream.write_all(&response);
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Both);
                head
            });
            (format!("http://127.0.0.1:{port}"), handle)
        }

        fn response(status_line: &str, headers: &[(&str, String)], body: &[u8]) -> Vec<u8> {
            let mut out = format!("HTTP/1.1 {status_line}\r\n").into_bytes();
            for (name, value) in headers {
                out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
            }
            out.extend_from_slice(b"Connection: close\r\n\r\n");
            out.extend_from_slice(body);
            out
        }

        fn fixed_response(status_line: &str, body: &[u8]) -> Vec<u8> {
            response(
                status_line,
                &[
                    ("Content-Type", "application/json".to_string()),
                    ("Content-Length", body.len().to_string()),
                ],
                body,
            )
        }

        /// Runs `fetch` on a worker thread so a hung fetcher fails the test instead of the run.
        fn fetch_with_deadline(url: String, deadline: Duration) -> Result<(u16, Vec<u8>), String> {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(fetcher().fetch(&url));
            });
            rx.recv_timeout(deadline).expect("fetch did not return before the deadline")
        }

        fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
            head.lines().find_map(|line| {
                let (n, v) = line.split_once(':')?;
                n.trim().eq_ignore_ascii_case(name).then(|| v.trim())
            })
        }

        /// Starts a loopback listener that waits for one connection and returns the first bytes
        /// the client sends (`None` if no connection arrived). It stops waiting once `stop` is set
        /// (after one final accept attempt, so a queued connection is never missed) or after 60 s.
        fn probe_listener() -> (u16, Arc<AtomicBool>, JoinHandle<Option<Vec<u8>>>) {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            listener
                .set_nonblocking(true)
                .expect("nonblocking listener");
            let port = listener.local_addr().unwrap().port();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(60);
                loop {
                    let stopping = stop_flag.load(Ordering::SeqCst) || Instant::now() >= deadline;
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream.set_nonblocking(false).ok();
                            stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
                            let mut buf = Vec::new();
                            let mut chunk = [0u8; 512];
                            while buf.len() < 2 {
                                match stream.read(&mut chunk) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                                }
                            }
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            return Some(buf);
                        }
                        Err(_) if stopping => return None,
                        Err(_) => thread::sleep(Duration::from_millis(20)),
                    }
                }
            });
            (port, stop, handle)
        }

        fn redirect_response(location: String) -> Vec<u8> {
            response(
                "302 Found",
                &[("Location", location), ("Content-Length", "0".to_string())],
                b"",
            )
        }

        const MANIFEST: &[u8] =
            br#"{"schema":1,"apps":{"atlasterm":{"version":"2.0.6","windows":{"version":"0.2.0","installer":"https://github.com/dogbewX/AtlasSuite/releases/x.exe"}}}}"#;

        #[test]
        fn returns_status_200_and_exact_body() {
            let (base, server) = one_shot_server(fixed_response("200 OK", MANIFEST));
            let (status, body) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("fetch ok");
            assert_eq!(status, 200);
            assert_eq!(body, MANIFEST);
            server.join().unwrap();
        }

        #[test]
        fn returns_404_status_without_error() {
            let body = b"404: Not Found";
            let (base, server) = one_shot_server(fixed_response("404 Not Found", body));
            let (status, got) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("a 404 is a status, not a transport error");
            assert_eq!(status, 404);
            assert_eq!(got, body);
            server.join().unwrap();
        }

        #[test]
        fn returns_other_statuses_verbatim() {
            let (base, server) = one_shot_server(fixed_response("503 Service Unavailable", b"busy"));
            let (status, _) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("fetch returns the status for the checker to judge");
            assert_eq!(status, 503);
            server.join().unwrap();
        }

        #[test]
        fn returns_empty_body_for_empty_200() {
            let (base, server) = one_shot_server(fixed_response("200 OK", b""));
            let (status, body) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("fetch ok");
            assert_eq!(status, 200);
            assert!(body.is_empty());
            server.join().unwrap();
        }

        #[test]
        fn sends_a_plain_get_with_atlasterm_user_agent() {
            let (base, server) = one_shot_server(fixed_response("200 OK", MANIFEST));
            fetch_with_deadline(format!("{base}/dogbewX/versions.json"), Duration::from_secs(30))
                .expect("fetch ok");
            let head = server.join().unwrap();
            let request_line = head.lines().next().unwrap_or_default();
            assert!(
                request_line.starts_with("GET /dogbewX/versions.json "),
                "unexpected request line: {request_line:?}"
            );
            let ua = header_value(&head, "User-Agent").expect("User-Agent header sent");
            assert_eq!(ua, format!("AtlasTerm/{}", atlasterm_core::VERSION));
        }

        #[test]
        fn sends_no_cookies_and_no_request_body() {
            let (base, server) = one_shot_server(fixed_response("200 OK", MANIFEST));
            fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                .expect("fetch ok");
            let head = server.join().unwrap();
            assert!(header_value(&head, "Cookie").is_none(), "cookie sent: {head}");
            if let Some(len) = header_value(&head, "Content-Length") {
                assert_eq!(len, "0", "GET must carry no body");
            }
            assert!(header_value(&head, "Transfer-Encoding").is_none());
        }

        #[test]
        fn body_of_exactly_64_kib_is_returned_whole() {
            let body = vec![b'a'; 65_536];
            let (base, server) = one_shot_server(fixed_response("200 OK", &body));
            let (status, got) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("fetch ok");
            assert_eq!(status, 200);
            assert_eq!(got.len(), 65_536);
            assert_eq!(got, body);
            server.join().unwrap();
        }

        #[test]
        fn oversized_body_is_capped_at_65_537_bytes() {
            let body = vec![b'x'; 400_000];
            let (base, server) = one_shot_server(fixed_response("200 OK", &body));
            let (status, got) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("an oversized body is truncated, not an error");
            assert_eq!(status, 200);
            assert_eq!(
                got.len(),
                READ_CAP,
                "must read exactly one byte past 64 KB so the manifest parser rejects it"
            );
            assert!(got.iter().all(|&b| b == b'x'));
            let _ = server.join();
        }

        #[test]
        fn oversized_chunked_body_is_capped() {
            let mut body = Vec::new();
            for _ in 0..50 {
                let chunk = vec![b'y'; 4096];
                body.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
                body.extend_from_slice(&chunk);
                body.extend_from_slice(b"\r\n");
            }
            body.extend_from_slice(b"0\r\n\r\n");
            let raw = response("200 OK", &[("Transfer-Encoding", "chunked".to_string())], &body);
            let (base, server) = one_shot_server(raw);
            let (status, got) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("fetch ok");
            assert_eq!(status, 200);
            assert!(got.len() > 65_536, "must read past 64 KB to detect oversize");
            assert!(got.len() <= READ_CAP, "read {} bytes", got.len());
            let _ = server.join();
        }

        #[test]
        fn chunked_small_body_is_reassembled() {
            let body = b"7\r\n{\"a\":1}\r\n2\r\n  \r\n0\r\n\r\n";
            let raw = response("200 OK", &[("Transfer-Encoding", "chunked".to_string())], body);
            let (base, server) = one_shot_server(raw);
            let (status, got) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("fetch ok");
            assert_eq!(status, 200);
            assert_eq!(got, b"{\"a\":1}  ");
            server.join().unwrap();
        }

        #[test]
        fn connection_refused_is_err() {
            // Bind then drop to obtain a loopback port with nothing listening.
            let port = {
                let l = TcpListener::bind("127.0.0.1:0").unwrap();
                l.local_addr().unwrap().port()
            };
            let result =
                fetch_with_deadline(format!("http://127.0.0.1:{port}/versions.json"), Duration::from_secs(40));
            assert!(result.is_err(), "expected Err, got {result:?}");
        }

        #[test]
        fn malformed_urls_are_err() {
            for url in ["", "not a url", "ftp://example.com/versions.json", "https://"] {
                let result = fetch_with_deadline(url.to_string(), Duration::from_secs(40));
                assert!(result.is_err(), "{url:?} should be Err, got {result:?}");
            }
        }

        #[test]
        fn stalled_server_times_out_with_err() {
            // Accepts the connection but never answers: the 15 s receive timeout must fire.
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let server = thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let _ = read_request_head(&mut stream);
                    let _ = stop_rx.recv_timeout(Duration::from_secs(90));
                }
            });
            let started = Instant::now();
            let result = fetch_with_deadline(
                format!("http://127.0.0.1:{port}/versions.json"),
                Duration::from_secs(60),
            );
            let elapsed = started.elapsed();
            assert!(result.is_err(), "stalled response must be Err, got {result:?}");
            assert!(
                elapsed >= Duration::from_secs(10),
                "timed out too early ({elapsed:?}); expected the 15 s receive timeout"
            );
            assert!(elapsed < Duration::from_secs(45), "timeout took {elapsed:?}");
            let _ = stop_tx.send(());
            let _ = server.join();
        }

        #[test]
        fn follows_http_to_http_redirect() {
            let (target, server_b) = one_shot_server(fixed_response("200 OK", MANIFEST));
            let (base, server_a) =
                one_shot_server(redirect_response(format!("{target}/versions.json")));
            let (status, body) =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(30))
                    .expect("redirect is followed");
            assert_eq!(status, 200);
            assert_eq!(body, MANIFEST);
            server_a.join().unwrap();
            let head = server_b.join().unwrap();
            let request_line = head.lines().next().unwrap_or_default();
            assert!(
                request_line.starts_with("GET /versions.json "),
                "unexpected request line at redirect target: {request_line:?}"
            );
        }

        #[test]
        fn follows_http_to_https_redirect() {
            let (port_b, stop, probe) = probe_listener();
            let (base, server_a) = one_shot_server(redirect_response(format!(
                "https://127.0.0.1:{port_b}/versions.json"
            )));
            let result =
                fetch_with_deadline(format!("{base}/versions.json"), Duration::from_secs(45));
            stop.store(true, Ordering::SeqCst);
            server_a.join().unwrap();
            let first = probe
                .join()
                .unwrap()
                .expect("redirect target received no connection; HTTPS redirect not followed");
            assert!(
                first.len() >= 2 && first[0] == 0x16 && first[1] == 0x03,
                "expected a TLS handshake record at the HTTPS target, got {first:02x?}"
            );
            assert!(
                result.is_err(),
                "TLS handshake to a plain listener must fail, got {result:?}"
            );
        }

        #[test]
        #[ignore = "needs network: real HTTPS origin"]
        fn refuses_https_to_http_redirect() {
            // httpbin.org rejects redirect targets that resolve to loopback or private addresses
            // (403 "redirect target is an internal address"), so the plain-HTTP target is a
            // public httpbin endpoint with a distinctive status: following the redirect would
            // return 299, refusing it returns the bare 302 or an Err.
            let url = "https://httpbin.org/redirect-to?url=http%3A%2F%2Fhttpbin.org%2Fstatus%2F299&status_code=302";
            let result = fetch_with_deadline(url.to_string(), Duration::from_secs(60));
            if let Ok((status, _)) = result {
                assert_ne!(status, 299, "HTTPS-to-HTTP redirect was followed");
                assert!(
                    (300..400).contains(&status),
                    "expected the 3xx to be returned unfollowed, got status {status}"
                );
            }
        }
    }
}
