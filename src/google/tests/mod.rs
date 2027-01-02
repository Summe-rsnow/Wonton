mod quota;

use super::http::{
    MAX_CACHED_AGENTS, PROXY_PROBE_URL, cached_agent, cached_agent_count, is_retryable_io_error,
    probe_proxy_url, request,
};
use super::oauth::{
    TOKEN_URL, USER_AGENT, USERINFO_URL, parse_email, parse_tokens_body, sanitize_oauth_error,
};
use super::quota_parse::{parse_code_assist, parse_quota, parse_quota_summary};
use super::quota_summary::{
    aggregate_bucket, build_account_quotas, build_account_quotas_at, merge_summary_groups,
    pick_min_window, summary_is_incomplete,
};
use super::*;
use crate::launch::ProxyConfig;

#[test]
fn builds_the_authorization_url() {
    let url = auth_url("http://127.0.0.1:8080/oauth-callback", "abc");
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
    assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2Foauth-callback"));
    assert!(url.contains("access_type=offline"));
    assert!(url.contains("state=abc"));
}

#[test]
fn reads_the_callback_and_oauth_errors() {
    assert_eq!(
        callback_query("GET /oauth-callback?state=xyz&code=4%2F0Abc HTTP/1.1"),
        Some(OAuthCallback::Code {
            code: "4/0Abc".to_owned(),
            state: Some("xyz".to_owned()),
        })
    );
    assert_eq!(
        callback_query("GET /oauth-callback?error=access_denied&state=xyz HTTP/1.1"),
        Some(OAuthCallback::Error {
            error: "access_denied".to_owned(),
            state: Some("xyz".to_owned()),
        })
    );
    assert_eq!(
        callback_query("GET /oauth-callback?error=access_denied HTTP/1.1"),
        Some(OAuthCallback::Error {
            error: "access_denied".to_owned(),
            state: None,
        })
    );
    assert_eq!(
        callback_query("GET /oauth-callback?flag&code=abc&state=xyz HTTP/1.1"),
        Some(OAuthCallback::Code {
            code: "abc".to_owned(),
            state: Some("xyz".to_owned()),
        })
    );
    assert_eq!(callback_query("GET /favicon.ico HTTP/1.1"), None);
    assert_eq!(
        callback_query("GET /oauth-callback?state=xyz HTTP/1.1"),
        None
    );
}

#[test]
fn reads_tokens_from_a_json_array_or_plain_text() {
    let json = r#"[{"refresh_token":"1//0gAAA"},{"refresh_token":"1//0gBBB"},{"refresh_token":"1//0gAAA"}]"#;
    assert_eq!(parse_tokens(json), vec!["1//0gAAA", "1//0gBBB"]);
    let text = "first 1//0gCCCCCCCCCCCCCCCCCCCCCCC then 1//0gDDDDDDDDDDDDDDDDDDDDDDD";
    assert_eq!(
        parse_tokens(text),
        vec![
            "1//0gCCCCCCCCCCCCCCCCCCCCCCC",
            "1//0gDDDDDDDDDDDDDDDDDDDDDDD"
        ]
    );
    assert!(parse_tokens("nothing here").is_empty());
}

#[test]
fn reads_quotas_and_drops_models_without_one() {
    let body = r#"{
        "models": {
            "MODEL_PLACEHOLDER_M35": {
                "displayName": "Claude Sonnet",
                "quotaInfo": {"remainingFraction": 0.78, "resetTime": "2026-11-14T14:00:00Z"}
            },
            "MODEL_PLACEHOLDER_M318": {"displayName": "Gemini Pro"},
            "no_name": {"quotaInfo": {"remainingFraction": 0.5}}
        }
    }"#;
    let quotas = parse_quota(body).expect("quotas");
    assert_eq!(quotas.len(), 2);
    assert_eq!(quotas[0].name, "Claude Sonnet");
    assert_eq!(quotas[0].remaining, 0.78);
    assert_eq!(quotas[0].reset.as_deref(), Some("2026-11-14T14:00:00Z"));
    assert_eq!(quotas[1].name, "no_name");
    assert_eq!(quotas[1].reset, None);
}

#[test]
fn reads_a_token_response_and_an_error() {
    let tokens = parse_tokens_body(
        r#"{"access_token":"ya29.x","expires_in":3600,"refresh_token":"1//0gA"}"#,
    )
    .expect("tokens");
    assert_eq!(tokens.access_token, "ya29.x");
    assert_eq!(tokens.refresh_token.as_deref(), Some("1//0gA"));
    assert!(parse_tokens_body(r#"{"error":"invalid_grant"}"#).is_err());
    assert!(parse_tokens_body("not json").is_err());
}

#[test]
fn reads_an_email() {
    assert_eq!(parse_email(r#"{"email":"a@b.c"}"#), Ok("a@b.c".to_owned()));
    assert!(parse_email("{}").is_err());
}

#[test]
fn parses_all_antigravity_manager_import_shapes_and_exports_json() {
    let array = r#"[{"email":"u1@gmail.com","refresh_token":"1//token_one"},{"name":"u2@gmail.com","token":{"refresh_token":"1//token_two"}},{"email":"dup","refresh_token":"1//token_one"},{"email":"bad","refresh_token":"not_google"}]"#;
    let parsed = parse_import_entries(array).expect("array import");
    assert_eq!(
        parsed,
        vec![
            ImportEntry {
                email: Some("u1@gmail.com".to_owned()),
                refresh_token: "1//token_one".to_owned()
            },
            ImportEntry {
                email: Some("u2@gmail.com".to_owned()),
                refresh_token: "1//token_two".to_owned()
            },
        ]
    );

    let wrapped_array = r#"{"accounts":[{"email":"a@b.c","refresh_token":"1//token_a"}]}"#;
    assert_eq!(
        parse_import_entries(wrapped_array).expect("wrapped").len(),
        1
    );

    let wrapped_map = r#"{"accounts":{"id1":{"email":"b@c.d","refresh_token":"1//token_b"}}}"#;
    assert_eq!(parse_import_entries(wrapped_map).expect("map").len(), 1);

    let top_map = r#"{"k1":{"email":"c@d.e","refresh_token":"1//token_c"}}"#;
    assert_eq!(parse_import_entries(top_map).expect("top map").len(), 1);

    let single_object = "\u{feff}{\"email\":\"d@e.f\",\"refresh_token\":\"1//token_d\"}";
    assert_eq!(
        parse_import_entries(single_object).expect("single").len(),
        1
    );

    assert!(parse_import_entries("[]").is_err());
    assert!(parse_import_entries("{bad").is_err());

    let exported = format_export_json(&[ExportAccount {
        email: "u1@gmail.com".to_owned(),
        refresh_token: "1//token_one".to_owned(),
    }])
    .expect("export json");
    let reparsed = parse_import_entries(&exported).expect("round trip");
    assert_eq!(reparsed.len(), 1);
    assert_eq!(reparsed[0].email.as_deref(), Some("u1@gmail.com"));
    assert_eq!(reparsed[0].refresh_token, "1//token_one");
}

#[test]
fn agent_cache_stays_bounded_under_distinct_proxies() {
    for port in 18000..18020 {
        let proxy_url = format!("http://127.0.0.1:{port}");
        cached_agent(Some(&proxy_url), 10).expect("agent");
    }
    assert!(
        cached_agent_count() <= MAX_CACHED_AGENTS,
        "cache grew past {MAX_CACHED_AGENTS}: {}",
        cached_agent_count()
    );
}

#[test]
fn retryable_io_error_matches_stale_tls_and_socket_drops_only() {
    for err in [
        "unexpected end of file",
        "unexpected EOF",
        "peer closed connection without sending TLS close_notify",
        "Connection reset by peer",
        "broken pipe",
        "connection aborted",
        "你的主机中的软件中止了一个已建立的连接。 (os error 10053)",
        "远程主机强迫关闭了一个现有的连接。 (os error 10054)",
        "CONNECT proxy failed: proxy server did not respond",
    ] {
        assert!(is_retryable_io_error(err), "should retry: {err}");
    }
    for err in [
        "HTTP 400 invalid_grant",
        "HTTP 401 Unauthorized",
        "invalid peer certificate",
        "connection refused",
    ] {
        assert!(!is_retryable_io_error(err), "should not retry: {err}");
    }
}

mod proxy_request_tests {
    use super::*;

    #[test]
    fn a_dead_proxy_fails_loudly() {
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
        };
        let error = request("GET", USERINFO_URL, &[], None, &proxy).expect_err("no proxy there");
        assert!(error.contains("经代理"), "{error}");
    }

    #[test]
    fn disabled_proxy_bypasses_dead_proxy_and_connects_directly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut buffer = [0_u8; 512];
            let _ = std::io::Read::read(&mut stream, &mut buffer);
            let _ = std::io::Write::write_all(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
        });
        let proxy = ProxyConfig {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
        };
        let (status, body) = request(
            "GET",
            &format!("http://127.0.0.1:{port}/health"),
            &[],
            None,
            &proxy,
        )
        .expect("direct request should bypass dead proxy");
        server.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, "ok");
    }

    #[test]
    fn the_quota_request_tunnels_through_the_configured_proxy() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let captured = seen.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut data = Vec::new();
            let mut buffer = [0_u8; 1024];
            while let Ok(read) = std::io::Read::read(&mut stream, &mut buffer) {
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
                if data.windows(2).any(|w| w == b"\r\n") {
                    break;
                }
            }
            *captured.lock().unwrap() = String::from_utf8_lossy(&data).to_string();
        });
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
        };
        let error = request(
            "POST",
            "https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels",
            &[],
            Some("{}"),
            &proxy,
        )
        .expect_err("the stub proxy never answers");
        server.join().unwrap();
        let request_line = seen.lock().unwrap().clone();
        assert!(
            request_line.contains("CONNECT daily-cloudcode-pa.googleapis.com:443"),
            "{request_line}"
        );
        assert!(error.contains("经代理"), "{error}");
    }

    #[test]
    fn proxy_probe_tunnels_and_rejects_dead_proxy() {
        let dead = ProxyConfig {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
        };
        assert!(probe_proxy_url(PROXY_PROBE_URL, &dead).is_err());

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let captured = seen.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut data = Vec::new();
            let mut buffer = [0_u8; 512];
            while let Ok(read) = std::io::Read::read(&mut stream, &mut buffer) {
                if read == 0 {
                    break;
                }
                data.extend_from_slice(&buffer[..read]);
                if data.windows(2).any(|w| w == b"\r\n") {
                    break;
                }
            }
            *captured.lock().unwrap() = String::from_utf8_lossy(&data).to_string();
        });
        let proxy = ProxyConfig {
            enabled: false,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
        };
        assert!(probe_proxy_url(PROXY_PROBE_URL, &proxy).is_err());
        server.join().unwrap();
        let request_line = seen.lock().unwrap().clone();
        assert!(
            request_line.contains("CONNECT www.gstatic.com:443"),
            "{request_line}"
        );
    }

    #[test]
    fn request_and_probe_retry_once_after_stale_connection_drop() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_thread = hits.clone();
        let server = std::thread::spawn(move || {
            for idx in 0..4 {
                let (mut stream, _) = listener.accept().expect("a connection");
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut req_buf = Vec::new();
                let mut chunk = [0_u8; 512];
                while !req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match std::io::Read::read(&mut stream, &mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req_buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let count = hits_thread.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if idx % 2 == 0 {
                    // Simulate a stale keep-alive / abrupt proxy disconnect on the first attempt.
                    drop(stream);
                    continue;
                }
                if req_buf.starts_with(b"CONNECT ") {
                    let _ = std::io::Write::write_all(
                        &mut stream,
                        b"HTTP/1.1 200 Connection Established\r\n\r\n",
                    );
                    let _ = std::io::Write::flush(&mut stream);
                    req_buf.clear();
                    while !req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match std::io::Read::read(&mut stream, &mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => req_buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                }
                let body = if count == 2 { "recovered" } else { "" };
                let status = if count == 2 {
                    "200 OK"
                } else {
                    "204 No Content"
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut stream, resp.as_bytes());
                let _ = std::io::Write::flush(&mut stream);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                while let Ok(n) = std::io::Read::read(&mut stream, &mut chunk) {
                    if n == 0 {
                        break;
                    }
                }
            }
        });

        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
        };
        let (status, body) = request("GET", "http://example.test/ok", &[], None, &proxy)
            .expect("request should recover on retry");
        assert_eq!(status, 200);
        assert_eq!(body, "recovered");

        let _latency = probe_proxy_url("http://example.test/generate_204", &proxy)
            .expect("probe should recover on retry");
        server.join().unwrap();
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 4);
    }

    #[test]
    #[ignore = "needs a proxy on 127.0.0.1:7890"]
    fn a_request_goes_through_the_proxy() {
        let proxy = ProxyConfig {
            enabled: true,
            protocol: "http".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 7890,
        };
        let (status, body) = request(
            "POST",
            TOKEN_URL,
            &[
                (
                    "Content-Type".to_owned(),
                    "application/x-www-form-urlencoded".to_owned(),
                ),
                ("User-Agent".to_owned(), USER_AGENT.to_owned()),
            ],
            Some("grant_type=refresh_token"),
            &proxy,
        )
        .expect("the proxy answers");
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("error"), "{body}");
    }
}

#[test]
fn sanitizes_oauth_errors_without_leaking_raw_body() {
    let json_err = sanitize_oauth_error(
        400,
        r#"{"error":"invalid_grant","error_description":"Bad Request","secret":"should-not-leak"}"#,
    );
    assert_eq!(json_err, "HTTP 400 (invalid_grant: Bad Request)");
    assert!(!json_err.contains("should-not-leak"));

    let raw_html =
        sanitize_oauth_error(502, "<html><body>upstream secret stack trace</body></html>");
    assert_eq!(raw_html, "HTTP 502");
    assert!(!raw_html.contains("stack trace"));

    let rate_limit = sanitize_oauth_error(429, r#"{"error":{"status":"RESOURCE_EXHAUSTED"}}"#);
    assert_eq!(rate_limit, "HTTP 429 (RESOURCE_EXHAUSTED)");
}

#[test]
fn pkce_pair_and_duplicate_callback_query_rejection() {
    let pkce = generate_pkce_pair().expect("pkce");
    assert_eq!(pkce.verifier.len(), 43);
    assert_eq!(pkce.challenge.len(), 43);
    assert_ne!(pkce.verifier, pkce.challenge);
    let url = auth_url_with_pkce(
        "http://127.0.0.1:8080/oauth-callback",
        "st",
        &pkce.challenge,
    );
    assert!(url.contains(&format!("code_challenge={}", pkce.challenge)));
    assert!(url.contains("code_challenge_method=S256"));

    assert!(callback_query("GET /oauth-callback?state=bad&code=abc&state=good HTTP/1.1").is_none());
    assert!(callback_query("GET /oauth-callback?state=s&code=a&code=b HTTP/1.1").is_none());
    assert!(callback_query("GET /oauth-callback?state=s&error=a&error=b HTTP/1.1").is_none());
}

#[test]
fn parse_tokens_body_clamps_extreme_expires_in() {
    let huge = parse_tokens_body(r#"{"access_token":"ya29.ok","expires_in":9223372036854775807}"#)
        .expect("huge expires_in");
    let now = nsh_core::time::unix_ms() as i64;
    assert!(huge.expires_at >= now);
    assert!(huge.expires_at <= now + 366 * 86_400 * 1000);

    let neg = parse_tokens_body(r#"{"access_token":"ya29.ok","expires_in":-500}"#)
        .expect("negative expires_in");
    assert!(neg.expires_at >= now - 1000);
}
