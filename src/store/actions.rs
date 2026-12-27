//! What the buttons do: the network and launcher work behind adding,
//! refreshing, switching, importing, and checking for updates. Every flow
//! reports through the notice line or dedicated status signals and keeps the
//! account list usable while it runs.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bento::shell::WindowProgressState;
use nsh_core::file_dialog::FileFilter;
use nsh_core::prelude::*;
use nsh_core::time::unix_ms;
use ring::rand::{SecureRandom, SystemRandom};

use super::quota::{access_token, refresh_account, refresh_account_if_idle, set_token};
use super::state::{
    ImportProgress, Tone, account_by_id, account_count, account_ids, busy, clear_notice,
    clear_selection, clear_taskbar_progress, commit_proxy_draft_if_dirty, export_items,
    insert_account, is_account_refreshing, launch_args, mark_last_used_account, proxy,
    proxy_testing, selected_account_ids, set_account_refreshing, set_busy, set_import_progress,
    set_notice, set_proxy_testing, set_switching_account_id, set_taskbar_progress,
    set_update_status, switching_account_id, update_checking,
};
use crate::google::{self, ImportEntry, OAuthCallback};
use crate::launch;

fn resolve_proxy_or_notify() -> Option<launch::ProxyConfig> {
    match commit_proxy_draft_if_dirty() {
        Ok(config) => Some(config),
        Err(error) => {
            set_notice(error, Tone::Bad);
            None
        }
    }
}

/// Runs `items` through up to `max_concurrency` staggered async workers,
/// invoking `on_progress` after each item and `on_done` once the last finishes.
fn run_concurrent_queue<T, R>(
    items: Vec<T>,
    max_concurrency: usize,
    worker_fn: impl Fn(T) -> std::pin::Pin<Box<dyn std::future::Future<Output = R>>> + 'static,
    on_progress: impl Fn(usize, usize, Option<&T>, Option<&R>) + 'static,
    on_done: impl Fn(Vec<R>) + 'static,
) where
    T: 'static,
    R: 'static,
{
    let total = items.len();
    let worker_count = total.min(max_concurrency).max(1);
    struct QueueState<T, R> {
        queue: VecDeque<T>,
        results: Vec<R>,
        completed: usize,
        remaining_workers: usize,
    }

    let state = Rc::new(RefCell::new(QueueState {
        queue: VecDeque::from(items),
        results: Vec::with_capacity(total),
        completed: 0,
        remaining_workers: worker_count,
    }));
    let worker_fn = Rc::new(worker_fn);
    let on_progress = Rc::new(on_progress);
    let on_done = Rc::new(on_done);

    {
        let st = state.borrow();
        on_progress(0, total, st.queue.front(), None);
    }

    for worker_index in 0..worker_count {
        let state = Rc::clone(&state);
        let worker_fn = Rc::clone(&worker_fn);
        let on_progress = Rc::clone(&on_progress);
        let on_done = Rc::clone(&on_done);
        spawn(async move {
            if worker_index > 0 {
                timer(Duration::from_millis(worker_index as u64 * 40)).await;
            }
            loop {
                let next_item = {
                    let mut st = state.borrow_mut();
                    let item = st.queue.pop_front();
                    if let Some(ref current) = item {
                        on_progress(st.completed, total, Some(current), None);
                    }
                    item
                };
                let Some(item) = next_item else {
                    break;
                };

                let result = worker_fn(item).await;

                let mut st = state.borrow_mut();
                st.completed += 1;
                on_progress(st.completed, total, None, Some(&result));
                st.results.push(result);
            }

            let finished_results = {
                let mut st = state.borrow_mut();
                st.remaining_workers -= 1;
                (st.remaining_workers == 0).then(|| std::mem::take(&mut st.results))
            };
            if let Some(results) = finished_results {
                on_done(results);
            }
        });
    }
}

/// Refreshes selected accounts when any are checked, otherwise refreshes all accounts.
pub(crate) fn refresh_selected_or_all() {
    if busy() || switching_account_id().is_some() {
        return;
    }
    if account_count() == 0 {
        set_notice("还没有账号", Tone::Info);
        return;
    }
    if resolve_proxy_or_notify().is_none() {
        return;
    }
    let selected = selected_account_ids();
    if selected.is_empty() {
        refresh_ids(account_ids(), false);
    } else {
        refresh_ids(selected, true);
    }
}

/// Refreshes every account's quota concurrently (up to 5 workers), reporting one notice at the end.
pub(crate) fn refresh_all() {
    if busy() || switching_account_id().is_some() {
        return;
    }
    if account_count() == 0 {
        set_notice("还没有账号", Tone::Info);
        return;
    }
    if resolve_proxy_or_notify().is_none() {
        return;
    }
    refresh_ids(account_ids(), false);
}

fn update_batch_taskbar_progress(completed: usize, total: usize) {
    if total == 0 {
        clear_taskbar_progress();
    } else if completed == 0 {
        set_taskbar_progress(WindowProgressState::Indeterminate, None);
    } else {
        set_taskbar_progress(
            WindowProgressState::Normal,
            Some(completed as f32 / total as f32),
        );
    }
}

fn refresh_ids(ids: Vec<u32>, is_selection: bool) {
    let ids: Vec<u32> = ids
        .into_iter()
        .filter(|&id| !is_account_refreshing(id))
        .collect();
    if ids.is_empty() {
        return;
    }
    let count = ids.len();
    for &id in &ids {
        set_account_refreshing(id, true);
    }
    set_busy(true);
    run_concurrent_queue(
        ids,
        5,
        |id| {
            Box::pin(async move {
                refresh_account(id).await;
                account_by_id(id).is_some_and(|account| account.error.is_some())
            })
        },
        |completed, total, _, _| {
            update_batch_taskbar_progress(completed, total);
        },
        move |failures| {
            clear_taskbar_progress();
            set_busy(false);
            let failed = failures.into_iter().filter(|failed| *failed).count();
            if failed == 0 {
                if is_selection {
                    set_notice(format!("已刷新 {count} 个选中账号"), Tone::Ok);
                } else {
                    set_notice("额度已刷新", Tone::Ok);
                }
            } else {
                set_notice(format!("{failed} 个账号刷新失败"), Tone::Bad);
            }
        },
    );
}

/// Adds every refresh token in `text`. Failures are counted, not fatal: one bad
/// token does not stop the rest.
pub(crate) fn add_tokens(text: String) {
    if busy() {
        set_notice("当前有其他操作正在进行，请稍候", Tone::Info);
        return;
    }
    let tokens = google::parse_tokens(&text);
    if tokens.is_empty() {
        set_notice("没有识别到 refresh_token", Tone::Bad);
        return;
    }
    let Some(proxy) = resolve_proxy_or_notify() else {
        return;
    };
    let total = tokens.len();
    set_busy(true);
    update_batch_taskbar_progress(0, total);
    spawn(async move {
        let mut added = 0;
        let mut failed = Vec::new();
        for (idx, token) in tokens.into_iter().enumerate() {
            match google::refresh(&token, proxy.clone()).await {
                Ok(tokens) => match google::email(&tokens.access_token, proxy.clone()).await {
                    Ok(email) => {
                        let id = insert_account(&email, &token);
                        set_token(id, tokens);
                        refresh_account_if_idle(id).await;
                        added += 1;
                    }
                    Err(error) => failed.push(error),
                },
                Err(error) => failed.push(error),
            }
            update_batch_taskbar_progress(idx + 1, total);
        }
        clear_taskbar_progress();
        set_busy(false);
        if failed.is_empty() {
            set_notice(format!("已添加 {added} 个账号"), Tone::Ok);
        } else {
            set_notice(
                format!("已添加 {added} 个，{} 个失败：{}", failed.len(), failed[0]),
                Tone::Bad,
            );
        }
    });
}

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

#[derive(Default, Clone, Copy)]
struct OAuthWaitingState(bool);

#[derive(Default, Clone, Copy)]
struct TargetLaunchingState(bool);

static OAUTH_CANCEL: AtomicBool = AtomicBool::new(false);

const MAX_OAUTH_REQUEST_LINE_BYTES: usize = 8192;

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

fn is_target_launching() -> bool {
    try_global::<TargetLaunchingState>()
        .map(|s| s.get().0)
        .unwrap_or(false)
}

fn set_target_launching(launching: bool) {
    if let Some(sig) = try_global::<TargetLaunchingState>() {
        sig.set(TargetLaunchingState(launching));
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
    let url = google::auth_url(&redirect_uri, &state);
    if !open_url(url).await {
        return Err("无法打开浏览器，请检查系统默认浏览器设置".to_owned());
    }

    let expected = state.clone();
    let code = blocking(move || wait_for_code(listener, &expected))
        .await
        .map_err(|e| e.to_string())??;
    let tokens = google::exchange_code(&code, &redirect_uri, proxy.clone()).await?;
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
pub(super) enum OAuthCallbackAction {
    Continue {
        status: &'static str,
        msg: &'static str,
    },
    Code(String),
    Error(String),
}

#[cfg(test)]
pub(super) fn read_http_request_line(stream: &mut impl Read) -> Option<String> {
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

pub(super) fn evaluate_oauth_callback_line(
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

const OAUTH_TOTAL_TIMEOUT: Duration = Duration::from_secs(300);
const OAUTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const OAUTH_READ_POLL_STEP: Duration = Duration::from_millis(200);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OAuthReadStatus {
    Line(String),
    InvalidOrTimedOut,
    Cancelled,
    OAuthTimedOut,
}

pub(super) fn read_http_request_line_bounded(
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

/// Imports the account already signed in on this machine, from the app's
/// own database.
pub(crate) fn import_local() {
    if busy() {
        set_notice("当前有其他操作正在进行，请稍候", Tone::Info);
        return;
    }
    let Some(proxy) = resolve_proxy_or_notify() else {
        return;
    };
    set_busy(true);
    set_notice("正在读取本机数据库…", Tone::Info);
    spawn(async move {
        let read = match blocking(crate::localdb::read_local_token).await {
            Ok(result) => result,
            Err(error) => Err(error.to_string()),
        };
        let token = match read {
            Ok(token) => token,
            Err(error) => {
                set_busy(false);
                set_notice(format!("导入失败：{error}"), Tone::Bad);
                return;
            }
        };
        match google::refresh_with_rate_retry(&token, proxy.clone()).await {
            Ok(tokens) => match google::email(&tokens.access_token, proxy).await {
                Ok(email) => {
                    let id = insert_account(&email, &token);
                    set_token(id, tokens);
                    set_busy(false);
                    set_notice(format!("已导入 {email}"), Tone::Ok);
                    refresh_account_if_idle(id).await;
                }
                Err(error) => {
                    set_busy(false);
                    set_notice(format!("导入失败：{error}"), Tone::Bad);
                }
            },
            Err(error) => {
                set_busy(false);
                set_notice(format!("导入失败：{error}"), Tone::Bad);
            }
        }
    });
}

/// Tests whether the configured HTTP proxy reaches Google cleanly and reports latency.
pub(crate) fn test_proxy_action(config: launch::ProxyConfig) {
    if proxy_testing() {
        return;
    }
    if let Err(error) = config.validate_endpoint() {
        set_notice(error, Tone::Bad);
        return;
    }
    set_proxy_testing(true);
    spawn(async move {
        let result = google::test_proxy(config).await;
        set_proxy_testing(false);
        match result {
            Ok(ms) => set_notice(format!("代理可用 · 延迟 {ms}ms"), Tone::Ok),
            Err(error) => set_notice(format!("代理测试失败：{error}"), Tone::Bad),
        }
    });
}

/// Starts the specified Antigravity client behind the saved proxy (or directly if disabled)
/// with its configured custom launch arguments, without switching credentials.
pub(crate) fn launch_target_app(target: launch::LaunchTarget) {
    if is_target_launching() || switching_account_id().is_some() {
        return;
    }
    clear_notice();
    let Some(proxy_cfg) = resolve_proxy_or_notify() else {
        return;
    };
    let args_cfg = launch_args();
    if let Err(error) = args_cfg.validate_target(target) {
        set_notice(error, Tone::Bad);
        return;
    }
    set_target_launching(true);
    spawn(async move {
        let proxy_for_blocking = proxy_cfg.clone();
        let result =
            blocking(move || launch::launch_target(target, &proxy_for_blocking, &args_cfg))
                .await
                .map_err(|e| e.to_string())
                .and_then(|res| res);
        set_target_launching(false);
        match result {
            Ok(pid) if proxy_cfg.enabled => set_notice(
                format!(
                    "已启动 {}（pid {pid}），代理 {}",
                    target.label(),
                    proxy_cfg.url()
                ),
                Tone::Ok,
            ),
            Ok(pid) => set_notice(
                format!("已启动 {}（pid {pid}），直连", target.label()),
                Tone::Ok,
            ),
            Err(error) => set_notice(error, Tone::Bad),
        }
    });
}

/// Refreshes credentials if needed, injects them for `target`, and launches it behind the proxy.
pub(crate) fn launch_account_target(id: u32, target: launch::LaunchTarget) {
    if switching_account_id().is_some() || is_target_launching() {
        return;
    }
    if is_account_refreshing(id) {
        set_notice("该账号正在刷新额度，请稍后再切换", Tone::Info);
        return;
    }
    let Some(account) = account_by_id(id) else {
        return;
    };
    let Some(proxy_cfg) = resolve_proxy_or_notify() else {
        return;
    };
    let args_cfg = launch_args();
    if let Err(error) = args_cfg.validate_target(target) {
        set_notice(error, Tone::Bad);
        return;
    }
    set_switching_account_id(Some(id));
    set_account_refreshing(id, true);
    set_notice(
        format!("正在切换 {} 至 {}…", account.email, target.label()),
        Tone::Info,
    );
    spawn(async move {
        let access = match access_token(&account).await {
            Ok(token) => token,
            Err(error) => {
                set_account_refreshing(id, false);
                set_switching_account_id(None);
                set_notice(format!("凭据续期失败：{error}"), Tone::Bad);
                return;
            }
        };
        let refreshed = account_by_id(id);
        let expires_at_ms = refreshed
            .as_ref()
            .map(|a| a.expires_at)
            .filter(|&exp| exp > 0)
            .unwrap_or_else(|| unix_ms() as i64 + 3_600_000);
        let creds = launch::SwitchCredentials {
            email: account.email.clone(),
            access_token: access,
            refresh_token: account.refresh_token.clone(),
            expires_at_ms,
        };
        let proxy_for_blocking = proxy_cfg.clone();
        let args_for_blocking = args_cfg.clone();
        let result = blocking(move || {
            launch::switch_and_launch(target, &proxy_for_blocking, &args_for_blocking, &creds)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|res| res);
        set_account_refreshing(id, false);
        set_switching_account_id(None);
        match result {
            Ok(launch::LaunchOutcome::Started { pid }) => {
                mark_last_used_account(&account.email);
                let route = if proxy_cfg.enabled {
                    format!("代理 {}", proxy_cfg.url())
                } else {
                    "直连".to_owned()
                };
                set_notice(
                    format!(
                        "已切换 {} 并启动 {}（pid {pid}），{route}",
                        account.email,
                        target.label()
                    ),
                    Tone::Ok,
                );
            }
            Ok(launch::LaunchOutcome::CredentialsOnly) => {
                mark_last_used_account(&account.email);
                set_notice(
                    format!(
                        "已写入 {} 的 {} 凭据（未检测到 agy.exe，可在终端运行 agy）",
                        account.email,
                        target.label()
                    ),
                    Tone::Ok,
                );
            }
            Err(error) => set_notice(error, Tone::Bad),
        }
    });
}

/// Refreshes one account now, from its own row.
pub(crate) fn refresh_account_now(id: u32) {
    if is_account_refreshing(id) || switching_account_id() == Some(id) {
        return;
    }
    if resolve_proxy_or_notify().is_none() {
        return;
    }
    set_account_refreshing(id, true);
    spawn(async move {
        refresh_account(id).await;
    });
}

/// Checks GitHub Releases for a newer version of Wonton.
pub(crate) fn check_for_updates_action() {
    let proxy_cfg = proxy();
    let proxy_url = proxy_cfg.enabled.then(|| proxy_cfg.url());
    bento::updater::run_update_check(
        crate::APP_META,
        proxy_url,
        update_checking,
        set_update_status,
    );
}

/// Exports either a single account, selected accounts, or all accounts as JSON.
pub(crate) fn export_accounts_action(single_id: Option<u32>) {
    let items = export_items(single_id);
    if items.is_empty() {
        set_notice("没有可导出的账号", Tone::Info);
        return;
    }
    let json = match google::format_export_json(&items) {
        Ok(json) => json,
        Err(error) => {
            set_notice(error, Tone::Bad);
            return;
        }
    };
    let count = items.len();
    let default_name = crate::format::default_export_filename(unix_ms() as i64);
    spawn(async move {
        let dialog = file_dialog()
            .file_name(&default_name)
            .filter(FileFilter::new("JSON", ["json"]))
            .title("导出账号");
        let path = match dialog.save_file().await {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                set_notice(format!("打开保存对话框失败：{error}"), Tone::Bad);
                return;
            }
        };
        let write_path = path.clone();
        let written = blocking(move || std::fs::write(&write_path, json))
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| format!("写入文件失败：{error}")));
        match written {
            Ok(()) => {
                if single_id.is_none() {
                    clear_selection();
                }
                set_notice(
                    format!("已导出 {count} 个账号至 {}", path.display()),
                    Tone::Ok,
                );
            }
            Err(error) => set_notice(error, Tone::Bad),
        }
    });
}

/// Imports an Antigravity-Manager JSON account export via a file open dialog,
/// refreshing tokens concurrently.
pub(crate) fn import_accounts_action() {
    if busy() {
        return;
    }
    let Some(proxy_cfg) = resolve_proxy_or_notify() else {
        return;
    };
    set_busy(true);
    spawn(async move {
        let dialog = file_dialog()
            .filter(FileFilter::new("JSON", ["json"]))
            .title("导入账号");
        let path = match dialog.open_file().await {
            Ok(path) => path,
            Err(error) => {
                set_busy(false);
                set_notice(format!("打开文件选择器失败：{error}"), Tone::Bad);
                return;
            }
        };
        let Some(path) = path else {
            set_busy(false);
            return;
        };

        let read_path = path.clone();
        let contents = blocking(move || std::fs::read_to_string(&read_path))
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| format!("读取文件失败：{error}")));
        let raw = match contents {
            Ok(raw) => raw,
            Err(error) => {
                set_busy(false);
                set_notice(error, Tone::Bad);
                return;
            }
        };

        let entries = match google::parse_import_entries(&raw) {
            Ok(entries) => entries,
            Err(error) => {
                set_busy(false);
                set_notice(error, Tone::Bad);
                return;
            }
        };

        run_batch_import(entries, proxy_cfg);
    });
}

fn run_batch_import(entries: Vec<ImportEntry>, proxy_cfg: launch::ProxyConfig) {
    let success_count = Rc::new(RefCell::new(0_usize));
    let success_prog = Rc::clone(&success_count);
    let success_done = Rc::clone(&success_count);

    run_concurrent_queue(
        entries,
        6,
        move |entry| {
            let proxy_cfg = proxy_cfg.clone();
            Box::pin(async move { import_one_entry(entry, proxy_cfg).await })
        },
        move |completed, total, starting, finished| {
            if let Some(res) = finished
                && res.is_ok()
            {
                *success_prog.borrow_mut() += 1;
            }
            let success = *success_prog.borrow();
            let current_email = if let Some(entry) = starting {
                entry
                    .email
                    .clone()
                    .unwrap_or_else(|| "正在验证 refresh_token…".to_owned())
            } else if let Some(res) = finished {
                match res {
                    Ok(email) => email.clone(),
                    Err(_) => "导入失败".to_owned(),
                }
            } else {
                "准备导入…".to_owned()
            };
            update_batch_taskbar_progress(completed, total);
            set_import_progress(Some(ImportProgress {
                current: completed,
                total,
                success,
                failed: completed.saturating_sub(success),
                current_email,
            }));
        },
        move |results| {
            let total = results.len();
            let success = *success_done.borrow();
            let failed = total.saturating_sub(success);
            let first_error = results
                .into_iter()
                .find_map(|res| res.err())
                .unwrap_or_default();

            clear_taskbar_progress();
            set_import_progress(None);
            set_busy(false);
            if failed == 0 {
                set_notice(format!("已导入 {success} 个账号"), Tone::Ok);
            } else if success > 0 {
                set_notice(
                    format!("导入完成：{success} 个成功，{failed} 个失败：{first_error}"),
                    Tone::Bad,
                );
            } else {
                set_notice(format!("导入失败：{first_error}"), Tone::Bad);
            }
        },
    );
}

async fn import_one_entry(
    entry: ImportEntry,
    proxy_cfg: launch::ProxyConfig,
) -> Result<String, String> {
    let tokens = google::refresh_with_rate_retry(&entry.refresh_token, proxy_cfg.clone()).await?;
    let email = google::email(&tokens.access_token, proxy_cfg).await?;
    let id = insert_account(&email, &entry.refresh_token);
    set_token(id, tokens);
    refresh_account_if_idle(id).await;
    Ok(email)
}
