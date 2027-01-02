//! Blocking HTTP transport via `ureq` with bounded `Agent` pooling and explicit proxy routing.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use nsh_core::prelude::*;

use super::AccountQuotaSnapshot;
use super::oauth::USER_AGENT;
use super::quota_parse::{parse_code_assist, parse_quota_summary};
use super::quota_summary::{build_account_quotas, merge_summary_groups, summary_is_incomplete};
use crate::launch::ProxyConfig;

const PROD_QUOTA_HOST: &str = "https://cloudcode-pa.googleapis.com";
const QUOTA_HOSTS: [&str; 3] = [
    "https://daily-cloudcode-pa.googleapis.com",
    "https://daily-cloudcode-pa.sandbox.googleapis.com",
    PROD_QUOTA_HOST,
];

/// Official Antigravity Hub egress User-Agent required by Google Cloud Code
/// endpoints (`loadCodeAssist`, `retrieveUserQuotaSummary`, Argon gating).
const HUB_USER_AGENT: &str =
    "antigravity/hub/2.28.0 (aidev_client; os_type=windows; arch=amd64; cl=1008300195)";

pub(super) const PROXY_PROBE_URL: &str = "https://www.gstatic.com/generate_204";
pub(super) const MAX_CACHED_AGENTS: usize = 8;

type AgentCacheKey = (Option<String>, u64);
type AgentCache = Mutex<Vec<(AgentCacheKey, ureq::Agent)>>;

static AGENT_CACHE: OnceLock<AgentCache> = OnceLock::new();

pub(super) fn is_retryable_io_error(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("unexpected end of file")
        || lower.contains("unexpected eof")
        || lower.contains("close_notify")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("connection aborted")
        || lower.contains("proxy server did not respond")
        || lower.contains("os error 10053")
        || lower.contains("os error 10054")
        || lower.contains("os error 10058")
        || lower.contains("os error 109")
        || lower.contains("os error 232")
}

fn is_retryable_ureq_error(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::Io(io_err) => matches!(
            io_err.kind(),
            std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::BrokenPipe
        ),
        ureq::Error::ConnectProxyFailed(msg) => is_retryable_io_error(msg),
        _ => is_retryable_io_error(&error.to_string()),
    }
}

fn post_cloudcode_host(
    host: &str,
    path: &str,
    headers: &[(String, String)],
    body: &str,
    proxy: &ProxyConfig,
) -> Result<String, String> {
    let url = format!("{host}{path}");
    let mut last_error = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(120));
        }
        let (status, text) = request("POST", &url, headers, Some(body), proxy)?;
        if !(200..300).contains(&status) {
            last_error = format!("HTTP {status}");
            if attempt == 0 && status >= 500 {
                continue;
            }
            return Err(last_error);
        }
        return Ok(text);
    }
    Err(if last_error.is_empty() {
        "额度接口全部失败".to_owned()
    } else {
        last_error
    })
}

/// Calls a Cloud Code internal endpoint synchronously in `QUOTA_HOSTS` order,
/// returning the responding host alongside the body.
fn post_cloudcode_sync_with_host(
    path: &str,
    access_token: &str,
    body: &str,
    proxy: &ProxyConfig,
) -> Result<(&'static str, String), String> {
    let headers = [
        ("Authorization".to_owned(), format!("Bearer {access_token}")),
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("User-Agent".to_owned(), HUB_USER_AGENT.to_owned()),
    ];
    let mut last_error = String::new();
    for host in QUOTA_HOSTS {
        match post_cloudcode_host(host, path, &headers, body, proxy) {
            Ok(text) => return Ok((host, text)),
            Err(error) => last_error = error,
        }
    }
    Err(if last_error.is_empty() {
        "额度接口全部失败".to_owned()
    } else {
        last_error
    })
}

/// Calls a Cloud Code internal endpoint synchronously in `QUOTA_HOSTS` order.
fn post_cloudcode_sync(
    path: &str,
    access_token: &str,
    body: &str,
    proxy: &ProxyConfig,
) -> Result<String, String> {
    post_cloudcode_sync_with_host(path, access_token, body, proxy).map(|(_, text)| text)
}

/// Fetches the account's tier (`loadCodeAssist`), grouped summary
/// (`retrieveUserQuotaSummary`), and model quotas (`fetchAvailableModels`).
pub async fn quota(access_token: &str, proxy: ProxyConfig) -> Result<AccountQuotaSnapshot, String> {
    let token = access_token.to_owned();
    blocking(move || {
        let (project_id, detected_tier) = match post_cloudcode_sync(
            "/v1internal:loadCodeAssist",
            &token,
            r#"{"metadata":{"ideType":"ANTIGRAVITY"}}"#,
            &proxy,
        ) {
            Ok(text) => parse_code_assist(&text),
            Err(_) => (None, None),
        };

        let summary_payload = match project_id {
            Some(ref pid) => serde_json::json!({ "project": pid }).to_string(),
            None => "{}".to_owned(),
        };

        // Run grouped summary and available-models queries concurrently once project_id is known.
        let (summary_res, models_res) = std::thread::scope(|scope| {
            let summary_handle = scope.spawn(|| {
                post_cloudcode_sync_with_host(
                    "/v1internal:retrieveUserQuotaSummary",
                    &token,
                    &summary_payload,
                    &proxy,
                )
            });
            let models_res = post_cloudcode_sync(
                "/v1internal:fetchAvailableModels",
                &token,
                &summary_payload,
                &proxy,
            );
            let summary_res = summary_handle
                .join()
                .map_err(|_| "retrieveUserQuotaSummary worker panicked".to_owned())
                .and_then(|res| res);
            (summary_res, models_res)
        });

        let mut summary_host: Option<&'static str> = None;
        let mut summary_groups = match summary_res {
            Ok((host, text)) => {
                let parsed = parse_quota_summary(&text);
                if !parsed.is_empty() {
                    summary_host = Some(host);
                    Some(parsed)
                } else {
                    None
                }
            }
            Err(error) => {
                log::warn!("retrieveUserQuotaSummary initial attempt failed: {error}");
                None
            }
        };
        if summary_groups.is_none() {
            std::thread::sleep(Duration::from_millis(150));
            match post_cloudcode_sync_with_host(
                "/v1internal:retrieveUserQuotaSummary",
                &token,
                &summary_payload,
                &proxy,
            ) {
                Ok((host, text)) => {
                    let parsed = parse_quota_summary(&text);
                    if !parsed.is_empty() {
                        summary_host = Some(host);
                        summary_groups = Some(parsed);
                    }
                }
                Err(error) => {
                    log::warn!("retrieveUserQuotaSummary retry failed: {error}");
                }
            }
        }
        let models_body = models_res?;

        // `daily-cloudcode-pa` can return HTTP 200 with a partial `groups` array
        // (e.g. missing Gemini or missing a `weekly` bucket). Fill gaps from prod
        // without adding an extra request on healthy complete responses.
        if let Some(groups) = summary_groups.take() {
            let merged = if summary_host != Some(PROD_QUOTA_HOST)
                && summary_is_incomplete(&groups, &models_body, detected_tier)
            {
                let headers = [
                    ("Authorization".to_owned(), format!("Bearer {token}")),
                    ("Content-Type".to_owned(), "application/json".to_owned()),
                    ("User-Agent".to_owned(), HUB_USER_AGENT.to_owned()),
                ];
                match post_cloudcode_host(
                    PROD_QUOTA_HOST,
                    "/v1internal:retrieveUserQuotaSummary",
                    &headers,
                    &summary_payload,
                    &proxy,
                ) {
                    Ok(text) => {
                        let fallback = parse_quota_summary(&text);
                        if fallback.is_empty() {
                            groups
                        } else {
                            merge_summary_groups(groups, fallback)
                        }
                    }
                    Err(error) => {
                        log::warn!("retrieveUserQuotaSummary prod backfill failed: {error}");
                        groups
                    }
                }
            } else {
                groups
            };
            summary_groups = Some(merged);
        }

        build_account_quotas(&models_body, summary_groups.as_deref(), detected_tier)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// One request through the proxy the user configured, blocking on the
/// request: NSH's own `fetch` follows the system proxy, which is exactly
/// what a user behind a proxy without the system setting does not have.
pub(super) async fn send(
    method: &str,
    url: String,
    headers: &[(&str, &str)],
    body: Option<String>,
    proxy: ProxyConfig,
) -> Result<(u16, String), String> {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    let method = method.to_owned();
    blocking(move || request(&method, &url, &headers, body.as_deref(), &proxy))
        .await
        .map_err(|error| error.to_string())?
}

/// Tests whether `proxy` can establish an HTTPS tunnel to Google and returns round-trip latency in ms.
pub async fn test_proxy(proxy: ProxyConfig) -> Result<u64, String> {
    proxy.validate_endpoint()?;
    blocking(move || probe_proxy_url(PROXY_PROBE_URL, &proxy))
        .await
        .map_err(|error| error.to_string())?
}

pub(super) fn cached_agent(
    proxy_url: Option<&str>,
    timeout_secs: u64,
) -> Result<ureq::Agent, String> {
    let cache = AGENT_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let key = (proxy_url.map(str::to_owned), timeout_secs);
    if let Ok(mut guard) = cache.lock()
        && let Some(pos) = guard.iter().position(|(existing, _)| *existing == key)
    {
        let entry = guard.remove(pos);
        let agent = entry.1.clone();
        guard.push(entry);
        return Ok(agent);
    }

    let proxy_opt = match proxy_url {
        Some(url) => Some(ureq::Proxy::new(url).map_err(|e| format!("代理地址无效：{e}"))?),
        None => None,
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .max_idle_connections(4)
        .max_idle_connections_per_host(2)
        .proxy(proxy_opt)
        .build()
        .into();

    if let Ok(mut guard) = cache.lock() {
        if let Some(pos) = guard.iter().position(|(existing, _)| *existing == key) {
            guard.remove(pos);
        } else if guard.len() >= MAX_CACHED_AGENTS {
            guard.remove(0);
        }
        guard.push((key, agent.clone()));
    }
    Ok(agent)
}

pub(super) fn evict_cached_agent(proxy_url: Option<&str>, timeout_secs: u64) {
    let Some(cache) = AGENT_CACHE.get() else {
        return;
    };
    let key = (proxy_url.map(str::to_owned), timeout_secs);
    if let Ok(mut guard) = cache.lock() {
        guard.retain(|(existing, _)| *existing != key);
    }
}

fn run_with_stale_retry<T>(
    proxy_url: Option<&str>,
    timeout_secs: u64,
    mut op: impl FnMut(ureq::Agent) -> Result<T, (String, bool)>,
) -> Result<T, String> {
    let agent = cached_agent(proxy_url, timeout_secs)?;
    match op(agent) {
        Ok(value) => Ok(value),
        Err((_error, true)) => {
            evict_cached_agent(proxy_url, timeout_secs);
            std::thread::sleep(Duration::from_millis(80));
            let fresh_agent = cached_agent(proxy_url, timeout_secs)?;
            op(fresh_agent).map_err(|(error, _)| error)
        }
        Err((error, false)) => Err(error),
    }
}

#[cfg(test)]
pub(super) fn cached_agent_count() -> usize {
    AGENT_CACHE
        .get()
        .and_then(|cache| cache.lock().ok().map(|guard| guard.len()))
        .unwrap_or(0)
}

pub(super) fn probe_proxy_url(url: &str, proxy: &ProxyConfig) -> Result<u64, String> {
    proxy.validate_endpoint()?;
    let proxy_url = proxy.url();
    run_with_stale_retry(Some(&proxy_url), 8, |agent| {
        let started = std::time::Instant::now();
        match agent.get(url).header("User-Agent", USER_AGENT).call() {
            Ok(response) => {
                let status = response.status().as_u16();
                if status < 400 {
                    Ok(started.elapsed().as_millis() as u64)
                } else {
                    Err((format!("代理返回 HTTP {status}"), false))
                }
            }
            Err(error) => {
                let retryable = is_retryable_ureq_error(&error);
                Err((
                    format!("经代理 {} 连接失败：{error}", proxy.display_url()),
                    retryable,
                ))
            }
        }
    })
}

fn send_with_headers<B>(
    mut req: ureq::RequestBuilder<B>,
    headers: &[(String, String)],
    finish: impl FnOnce(
        ureq::RequestBuilder<B>,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    for (name, value) in headers {
        req = req.header(name.as_str(), value.as_str());
    }
    finish(req)
}

const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

/// The blocking request itself, on a blocking thread.
pub(super) fn request(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    proxy: &ProxyConfig,
) -> Result<(u16, String), String> {
    proxy.validate()?;
    let proxy_url = proxy.enabled.then(|| proxy.url());
    run_with_stale_retry(proxy_url.as_deref(), 20, |agent| {
        let response = match (method, body) {
            ("POST", Some(body)) => send_with_headers(agent.post(url), headers, |r| r.send(body)),
            ("POST", None) => send_with_headers(agent.post(url), headers, |r| r.send_empty()),
            ("PUT", Some(body)) => send_with_headers(agent.put(url), headers, |r| r.send(body)),
            ("PATCH", Some(body)) => send_with_headers(agent.patch(url), headers, |r| r.send(body)),
            ("GET", None) => send_with_headers(agent.get(url), headers, |r| r.call()),
            ("HEAD", None) => send_with_headers(agent.head(url), headers, |r| r.call()),
            ("DELETE", None) => send_with_headers(agent.delete(url), headers, |r| r.call()),
            (other, _) => return Err((format!("不支持的 HTTP 方法：{other}"), false)),
        };
        match response {
            Ok(mut response) => {
                let status = response.status().as_u16();
                response
                    .body_mut()
                    .with_config()
                    .limit(MAX_RESPONSE_BYTES)
                    .read_to_string()
                    .map(|text| (status, text))
                    .map_err(|e| {
                        let retryable = is_retryable_ureq_error(&e);
                        (format!("读取响应失败：{e}"), retryable)
                    })
            }
            Err(error) if proxy.enabled => {
                let retryable = is_retryable_ureq_error(&error);
                Err((
                    format!(
                        "经代理 {proxy} 请求失败：{error}",
                        proxy = proxy.display_url()
                    ),
                    retryable,
                ))
            }
            Err(error) => {
                let retryable = is_retryable_ureq_error(&error);
                Err((format!("直接请求失败：{error}"), retryable))
            }
        }
    })
}
