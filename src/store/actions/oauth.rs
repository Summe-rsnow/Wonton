//! Browser loopback OAuth2 + PKCE flow and bounded HTTP callback listener.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nsh_core::prelude::*;
use ring::rand::{SecureRandom, SystemRandom};

use super::super::quota::{refresh_account_if_idle, set_token};
use super::super::state::{Tone, busy, insert_account, set_busy, set_notice};
use super::resolve_proxy_or_notify;
use crate::google::{self, OAuthCallback};
use crate::launch;

#[derive(Default, Clone, Copy)]
struct OAuthWaitingState(bool);

static OAUTH_CANCEL: AtomicBool = AtomicBool::new(false);

const MAX_OAUTH_REQUEST_LINE_BYTES: usize = 8192;
const OAUTH_TOTAL_TIMEOUT: Duration = Duration::from_secs(300);
const OAUTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const OAUTH_READ_POLL_STEP: Duration = Duration::from_millis(200);

fn generate_oauth_state() -> Result<String, String> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 24];
    rng.fill(&mut bytes)
        .map_err(|_| "无法生成随机 state".to_owned())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn oauth_waiting() -> bool {
    try_global::<OAuthWaitingState>()
        .map(|s| s.get().0)
        .unwrap_or(false)
}

fn set_oauth_waiting(waiting: bool) {
    if let Some(sig) = try_global::<OAuthWaitingState>() {
        sig.set(OAuthWaitingState(waiting));
    }
}

pub(crate) fn cancel_oauth() {
    OAUTH_CANCEL.store(true, Ordering::Release);
    set_notice("正在取消授权…", Tone::Info);
}

/// Opens the browser, waits for Google's redirect on a loopback port, and
/// adds the account it belongs to.
pub(crate) fn add_account_by_oauth() {
    if oauth_waiting() {
        set_notice("已有浏览器授权正在进行中", Tone::Info);
        return;
    }
    if busy() {
        set_notice("当前有其他操作正在进行，请稍候", Tone::Info);
        return;
    }
    let Some(proxy) = resolve_proxy_or_notify() else {
        return;
    };
    OAUTH_CANCEL.store(false, Ordering::Release);
    set_oauth_waiting(true);
    set_busy(true);
    set_notice("等待浏览器授权…", Tone::Info);
    spawn(async move {
        let outcome = login(proxy).await;
        set_oauth_waiting(false);
        match outcome {
            Ok((email, id)) => {
                set_busy(false);
                set_notice(format!("已添加 {email}"), Tone::Ok);
                refresh_account_if_idle(id).await;
            }
            Err(error) => {
                set_busy(false);
                set_notice(format!("授权失败：{error}"), Tone::Bad);
            }
        }
    });
}

/// The whole browser flow: listen, open, wait, exchange, read the e-mail.
async fn login(proxy: launch::ProxyConfig) -> Result<(String, u32), String> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("无法监听本地端口：{e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth-callback");
    let state = generate_oauth_state()?;
    let pkce = google::generate_pkce_pair()?;
    let url = google::auth_url_with_pkce(&redirect_uri, &state, &pkce.challenge);
    if !open_url(url).await {
        return Err("无法打开浏览器，请检查系统默认浏览器设置".to_owned());
    }

    let expected = state.clone();
    let code = blocking(move || wait_for_code(listener, &expected))
        .await
        .map_err(|e| e.to_string())??;
    let tokens =
        google::exchange_code_with_pkce(&code, &redirect_uri, Some(&pkce.verifier), proxy.clone())
            .await?;
    let email = google::email(&tokens.access_token, proxy).await?;
    let refresh_token = tokens
        .refresh_token
        .clone()
        .ok_or("Google 没有返回 refresh_token")?;
    let id = insert_account(&email, &refresh_token);
    set_token(id, tokens);
    Ok((email, id))
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::store) enum OAuthCallbackAction {
    Continue {
        status: &'static str,
        msg: &'static str,
    },
    Code(String),
    Error(String),
}

#[cfg(test)]
pub(in crate::store) fn read_http_request_line(stream: &mut impl Read) -> Option<String> {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0_u8; 512];
    loop {
        if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
            return Some(String::from_utf8_lossy(&buf[..pos]).into_owned());
        }
        if buf.len() >= MAX_OAUTH_REQUEST_LINE_BYTES {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                    return Some(
                        String::from_utf8_lossy(&buf[..pos])
                            .trim_end_matches('\r')
                            .to_owned(),
                    );
                }
                return None;
            }
            Ok(n) => {
                let take = n.min(MAX_OAUTH_REQUEST_LINE_BYTES - buf.len());
                buf.extend_from_slice(&chunk[..take]);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

pub(in crate::store) fn evaluate_oauth_callback_line(
    line: &str,
    expected_state: &str,
) -> OAuthCallbackAction {
    let Some(callback) = google::callback_query(line) else {
        return OAuthCallbackAction::Continue {
            status: "200 OK",
            msg: "已忽略这次请求。",
        };
    };
    let cb_state = match &callback {
        OAuthCallback::Code { state, .. } | OAuthCallback::Error { state, .. } => state.as_deref(),
    };
    if cb_state != Some(expected_state) {
        return OAuthCallbackAction::Continue {
            status: "400 Bad Request",
            msg: "state 不匹配，已拒绝。",
        };
    }
    match callback {
        OAuthCallback::Code { code, .. } => OAuthCallbackAction::Code(code),
        OAuthCallback::Error { error, .. } => {
            OAuthCallbackAction::Error(format!("授权被拒绝：{error}"))
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::store) enum OAuthReadStatus {
    Line(String),
    InvalidOrTimedOut,
    Cancelled,
    OAuthTimedOut,
}

pub(in crate::store) fn read_http_request_line_bounded(
    stream: &mut std::net::TcpStream,
    req_deadline: std::time::Instant,
    oauth_deadline: std::time::Instant,
    cancel_flag: &AtomicBool,
) -> OAuthReadStatus {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0_u8; 512];
    loop {
        if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
            return OAuthReadStatus::Line(String::from_utf8_lossy(&buf[..pos]).into_owned());
        }
        if buf.len() >= MAX_OAUTH_REQUEST_LINE_BYTES {
            return OAuthReadStatus::InvalidOrTimedOut;
        }
        if cancel_flag.load(Ordering::Acquire) {
            return OAuthReadStatus::Cancelled;
        }
        let now = std::time::Instant::now();
        if now >= oauth_deadline {
            return OAuthReadStatus::OAuthTimedOut;
        }
        let effective_deadline = req_deadline.min(oauth_deadline);
        if now >= effective_deadline {
            return OAuthReadStatus::InvalidOrTimedOut;
        }
        let step = (effective_deadline - now).min(OAUTH_READ_POLL_STEP);
        let _ = stream.set_read_timeout(Some(step));

        match stream.read(&mut chunk) {
            Ok(0) => {
                if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                    return OAuthReadStatus::Line(
                        String::from_utf8_lossy(&buf[..pos])
                            .trim_end_matches('\r')
                            .to_owned(),
                    );
                }
                return OAuthReadStatus::InvalidOrTimedOut;
            }
            Ok(n) => {
                let take = n.min(MAX_OAUTH_REQUEST_LINE_BYTES - buf.len());
                buf.extend_from_slice(&chunk[..take]);
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return OAuthReadStatus::InvalidOrTimedOut,
        }
    }
}

/// Serves the callback request and returns its `code`. Runs on a blocking
/// thread, so the wait does not stall the UI.
fn wait_for_code(listener: TcpListener, expected_state: &str) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("无法设置监听超时：{e}"))?;
    let oauth_deadline = std::time::Instant::now() + OAUTH_TOTAL_TIMEOUT;
    loop {
        if OAUTH_CANCEL.load(Ordering::Acquire) {
            return Err("已取消授权".to_owned());
        }
        if std::time::Instant::now() >= oauth_deadline {
            return Err("等待授权超时".to_owned());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let req_deadline =
                    (std::time::Instant::now() + OAUTH_REQUEST_TIMEOUT).min(oauth_deadline);
                let page = |status: &str, message: &str| {
                    let safe = escape_html(message);
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
                         Connection: close\r\n\r\n<!doctype html><meta charset=\"utf-8\">\
                         <body style=\"font-family:system-ui;padding:40px\"><p>{safe}</p>\
                         <p>可以关闭此页面。</p></body>"
                    )
                };
                let line = match read_http_request_line_bounded(
                    &mut stream,
                    req_deadline,
                    oauth_deadline,
                    &OAUTH_CANCEL,
                ) {
                    OAuthReadStatus::Line(line) => line,
                    OAuthReadStatus::Cancelled => return Err("已取消授权".to_owned()),
                    OAuthReadStatus::OAuthTimedOut => return Err("等待授权超时".to_owned()),
                    OAuthReadStatus::InvalidOrTimedOut => {
                        let _ = stream
                            .write_all(page("400 Bad Request", "无效的回调请求。").as_bytes());
                        continue;
                    }
                };
                match evaluate_oauth_callback_line(&line, expected_state) {
                    OAuthCallbackAction::Continue { status, msg } => {
                        let _ = stream.write_all(page(status, msg).as_bytes());
                        continue;
                    }
                    OAuthCallbackAction::Code(code) => {
                        let _ = stream.write_all(page("200 OK", "授权成功。").as_bytes());
                        return Ok(code);
                    }
                    OAuthCallbackAction::Error(msg) => {
                        let _ = stream.write_all(page("200 OK", &msg).as_bytes());
                        return Err(msg);
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("接收回调失败：{error}")),
        }
    }
}
