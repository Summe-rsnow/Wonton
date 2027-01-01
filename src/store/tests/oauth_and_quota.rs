use super::*;

#[test]
fn merge_quota_models_preserves_unexpired_resets_and_drops_expired_on_refresh() {
    let now_ms = crate::format::parse_rfc3339("2026-11-25T10:00:00Z").expect("now");
    let prev = vec![
        ModelQuota {
            name: "Gemini".to_owned(),
            remaining: 0.84,
            reset: Some("2026-11-25T09:30:00Z".to_owned()),
            weekly_remaining: Some(0.88),
            weekly_reset: Some("2026-12-02T00:00:00Z".to_owned()),
            is_weekly_only: false,
        },
        ModelQuota {
            name: "Claude 4.6 / GPT".to_owned(),
            remaining: 0.90,
            reset: Some("2026-11-25T13:00:00Z".to_owned()),
            weekly_remaining: Some(0.95),
            weekly_reset: Some("2026-12-01T18:00:00Z".to_owned()),
            is_weekly_only: false,
        },
    ];

    let next = vec![
        ModelQuota {
            name: "Gemini".to_owned(),
            remaining: 1.0,
            reset: None,
            weekly_remaining: Some(1.0),
            weekly_reset: None,
            is_weekly_only: false,
        },
        ModelQuota {
            name: "Claude 5.5 / GPT".to_owned(),
            remaining: 1.0,
            reset: None,
            weekly_remaining: Some(1.0),
            weekly_reset: None,
            is_weekly_only: false,
        },
    ];

    let merged = merge_quota_models(&prev, next, now_ms);
    assert_eq!(merged[0].name, "Gemini");
    assert_eq!(merged[0].reset, None);
    assert_eq!(
        merged[0].weekly_reset.as_deref(),
        Some("2026-12-02T00:00:00Z")
    );

    assert_eq!(merged[1].name, "Claude 5.5 / GPT");
    assert_eq!(merged[1].reset.as_deref(), Some("2026-11-25T13:00:00Z"));
    assert_eq!(
        merged[1].weekly_reset.as_deref(),
        Some("2026-12-01T18:00:00Z")
    );

    let fresh = vec![ModelQuota {
        name: "Claude 5.5 / GPT".to_owned(),
        remaining: 0.80,
        reset: Some("2026-11-25T15:00:00Z".to_owned()),
        weekly_remaining: Some(0.90),
        weekly_reset: Some("2026-12-03T00:00:00Z".to_owned()),
        is_weekly_only: false,
    }];
    let merged_fresh = merge_quota_models(&prev, fresh, now_ms);
    assert_eq!(
        merged_fresh[0].reset.as_deref(),
        Some("2026-11-25T15:00:00Z")
    );
    assert_eq!(
        merged_fresh[0].weekly_reset.as_deref(),
        Some("2026-12-03T00:00:00Z")
    );
}

#[test]
fn oauth_callback_rejects_mismatched_state_with_400_and_keeps_waiting() {
    use super::super::actions::{OAuthCallbackAction, evaluate_oauth_callback_line};

    assert_eq!(
        evaluate_oauth_callback_line(
            "GET /oauth-callback?code=evil&state=wrong HTTP/1.1",
            "expected-state"
        ),
        OAuthCallbackAction::Continue {
            status: "400 Bad Request",
            msg: "state 不匹配，已拒绝。",
        }
    );
    assert_eq!(
        evaluate_oauth_callback_line(
            "GET /oauth-callback?code=missing-state HTTP/1.1",
            "expected-state"
        ),
        OAuthCallbackAction::Continue {
            status: "400 Bad Request",
            msg: "state 不匹配，已拒绝。",
        }
    );
    assert_eq!(
        evaluate_oauth_callback_line("GET /favicon.ico HTTP/1.1", "expected-state"),
        OAuthCallbackAction::Continue {
            status: "200 OK",
            msg: "已忽略这次请求。",
        }
    );
    assert_eq!(
        evaluate_oauth_callback_line(
            "GET /oauth-callback?code=real-code&state=expected-state HTTP/1.1",
            "expected-state"
        ),
        OAuthCallbackAction::Code("real-code".to_owned())
    );
}

#[test]
fn oauth_request_line_reader_handles_fragmented_and_oversized_reads() {
    use super::super::actions::read_http_request_line;
    use std::io::{self, Read};

    struct ChunkedReader<'a> {
        data: &'a [u8],
        pos: usize,
        chunk: usize,
    }
    impl Read for ChunkedReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let n = self.chunk.min(buf.len()).min(self.data.len() - self.pos);
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    let raw = b"GET /oauth-callback?code=4%2Fabc&state=s1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
    let mut reader = ChunkedReader {
        data: raw,
        pos: 0,
        chunk: 3,
    };
    assert_eq!(
        read_http_request_line(&mut reader).as_deref(),
        Some("GET /oauth-callback?code=4%2Fabc&state=s1 HTTP/1.1")
    );

    let oversized = vec![b'A'; 9000];
    let mut big_reader = ChunkedReader {
        data: &oversized,
        pos: 0,
        chunk: 512,
    };
    assert_eq!(read_http_request_line(&mut big_reader), None);
}

#[test]
fn oauth_bounded_reader_enforces_total_request_deadline_and_cancel() {
    use super::super::actions::{OAuthReadStatus, read_http_request_line_bounded};
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    // Trickling client sending 1 byte every 30ms must still time out at the overall request deadline.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let trickler = std::thread::spawn(move || {
        let mut client = TcpStream::connect(addr).unwrap();
        for _ in 0..20 {
            if client.write_all(b"A").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    let (mut server, _) = listener.accept().unwrap();
    let cancel = AtomicBool::new(false);
    let now = Instant::now();
    let res = read_http_request_line_bounded(
        &mut server,
        now + Duration::from_millis(120),
        now + Duration::from_secs(10),
        &cancel,
    );
    assert_eq!(res, OAuthReadStatus::InvalidOrTimedOut);
    assert!(
        now.elapsed() < Duration::from_secs(2),
        "trickling client must not extend total request deadline"
    );
    drop(server);
    let _ = trickler.join();

    // Cancel flag interrupts a stalled client promptly.
    let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let cancel2 = Arc::new(AtomicBool::new(false));
    let cancel2_bg = Arc::clone(&cancel2);
    let staller = std::thread::spawn(move || {
        let _client = TcpStream::connect(addr2).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        cancel2_bg.store(true, Ordering::Release);
        std::thread::sleep(Duration::from_millis(400));
    });
    let (mut server2, _) = listener2.accept().unwrap();
    let now2 = Instant::now();
    let res2 = read_http_request_line_bounded(
        &mut server2,
        now2 + Duration::from_secs(5),
        now2 + Duration::from_secs(10),
        &cancel2,
    );
    assert_eq!(res2, OAuthReadStatus::Cancelled);
    drop(server2);
    let _ = staller.join();
}

#[test]
fn merge_quota_models_drops_expired_weekly_and_non_argon_carryover() {
    let now_ms = crate::format::parse_rfc3339("2026-11-25T10:00:00Z").expect("now");
    let prev = vec![ModelQuota {
        name: "Gemini".to_owned(),
        remaining: 0.25,
        reset: Some("2026-11-25T09:00:00Z".to_owned()),
        weekly_remaining: Some(0.10),
        weekly_reset: Some("2026-11-25T09:30:00Z".to_owned()),
        is_weekly_only: false,
    }];

    // Missing weekly_remaining must NOT inherit an already-expired weekly window.
    let next_5h = vec![ModelQuota {
        name: "Gemini".to_owned(),
        remaining: 0.90,
        reset: Some("2026-11-25T14:00:00Z".to_owned()),
        weekly_remaining: None,
        weekly_reset: None,
        is_weekly_only: false,
    }];
    let merged_5h = merge_quota_models(&prev, next_5h, now_ms);
    assert_eq!(merged_5h[0].weekly_remaining, None);
    assert_eq!(merged_5h[0].weekly_reset, None);

    // Tier downgrade to weekly-only must NOT overwrite with an expired 5H window.
    let next_weekly = vec![ModelQuota {
        name: "Gemini".to_owned(),
        remaining: 0.75,
        reset: Some("2026-12-01T10:00:00Z".to_owned()),
        weekly_remaining: Some(0.75),
        weekly_reset: Some("2026-12-01T10:00:00Z".to_owned()),
        is_weekly_only: true,
    }];
    let merged_weekly = merge_quota_models(&prev, next_weekly, now_ms);
    assert!(merged_weekly[0].is_weekly_only);
    assert!((merged_weekly[0].remaining - 0.75).abs() < f32::EPSILON);
}

#[test]
fn is_dead_token_ignores_generic_400_and_proxy_401() {
    assert!(is_dead_token(
        "续期失败：HTTP 400 (invalid_grant: Bad Request)"
    ));
    assert!(is_dead_token("续期失败：HTTP 400 (unauthorized_client)"));
    assert!(is_dead_token("续期失败：HTTP 401"));
    assert!(!is_dead_token(
        "续期失败：HTTP 400 (temporarily_unavailable)"
    ));
    assert!(!is_dead_token(
        "经代理 http://127.0.0.1:7890 请求失败：HTTP 401"
    ));
}
