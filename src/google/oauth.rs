//! Google OAuth URL construction, callback parsing, token exchange/refresh,
//! userinfo lookup, and JSON import/export helpers.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use base64::Engine as _;
use nsh_core::prelude::*;
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::Value;

use super::http::send;
use super::{ExportAccount, ImportEntry, OAuthCallback, Tokens};
use crate::launch::ProxyConfig;

/// The Antigravity Google OAuth client credentials.
const OAUTH_CLIENT_ID: &str =
    "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com";
const OAUTH_CLIENT_SECRET: &str = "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";

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub(super) const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub(super) const USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
/// The IDE's OAuth user agent.
pub(super) const USER_AGENT: &str = "vscode/1.X.X (Antigravity/4.3.0)";

/// The scopes Antigravity's own login asks for.
const SCOPES: &str = "openid \
https://www.googleapis.com/auth/cloud-platform \
https://www.googleapis.com/auth/userinfo.email \
https://www.googleapis.com/auth/userinfo.profile \
https://www.googleapis.com/auth/cclog \
https://www.googleapis.com/auth/experimentsandconfigs";

/// The form headers every token request sends.
const FORM_HEADERS: &[(&str, &str)] = &[
    ("Content-Type", "application/x-www-form-urlencoded"),
    ("User-Agent", USER_AGENT),
];

/// RFC 7636 S256 PKCE verifier/challenge pair for loopback OAuth flows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

/// Generates a CSPRNG S256 PKCE verifier/challenge pair using `ring`.
pub fn generate_pkce_pair() -> Result<PkcePair, String> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 32];
    rng.fill(&mut bytes)
        .map_err(|_| "无法生成随机 PKCE verifier".to_owned())?;
    let verifier = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    let challenge = pkce_challenge_s256(&verifier);
    Ok(PkcePair {
        verifier,
        challenge,
    })
}

pub(super) fn pkce_challenge_s256(verifier: &str) -> String {
    let hash = digest(&SHA256, verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash.as_ref())
}

/// The authorization URL a browser opens (without PKCE, kept for compatibility).
#[cfg(test)]
pub fn auth_url(redirect_uri: &str, state: &str) -> String {
    build_auth_url(redirect_uri, state, None)
}

/// The authorization URL a browser opens with an S256 PKCE challenge.
pub fn auth_url_with_pkce(redirect_uri: &str, state: &str, code_challenge: &str) -> String {
    build_auth_url(redirect_uri, state, Some(code_challenge))
}

fn build_auth_url(redirect_uri: &str, state: &str, code_challenge: Option<&str>) -> String {
    let mut params = vec![
        ("client_id", OAUTH_CLIENT_ID),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("include_granted_scopes", "true"),
        ("state", state),
    ];
    if let Some(challenge) = code_challenge {
        params.push(("code_challenge", challenge));
        params.push(("code_challenge_method", "S256"));
    }
    let query = params
        .iter()
        .map(|(key, value)| format!("{key}={}", percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{AUTH_URL}?{query}")
}

/// Reads `code` or `error` and `state` from the callback request line
/// (`GET /oauth-callback?code=..&state=.. HTTP/1.1` or `?error=..&state=..`).
/// Rejects duplicate `code`, `state`, or `error` parameters.
pub fn callback_query(request_line: &str) -> Option<OAuthCallback> {
    let target = request_line.split_whitespace().nth(1)?;
    let (path, raw) = target.split_once('?')?;
    if path != "/oauth-callback" {
        return None;
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in raw.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode(value);
        match key {
            "code" => {
                if code.is_some() {
                    return None;
                }
                if !value.is_empty() {
                    code = Some(value);
                }
            }
            "state" => {
                if state.is_some() {
                    return None;
                }
                if !value.is_empty() {
                    state = Some(value);
                }
            }
            "error" => {
                if error.is_some() {
                    return None;
                }
                if !value.is_empty() {
                    error = Some(value);
                }
            }
            _ => {}
        }
    }
    if let Some(error) = error {
        return Some(OAuthCallback::Error { error, state });
    }
    code.map(|code| OAuthCallback::Code { code, state })
}

/// Extracts the refresh tokens a user pasted: a JSON array of objects with a
/// `refresh_token`, or any text holding `1//…` tokens. Deduplicated in order.
pub fn parse_tokens(input: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(input.trim()) {
        for item in items {
            if let Some(token) = item.get("refresh_token").and_then(Value::as_str) {
                tokens.push(token.to_owned());
            }
        }
    }
    if tokens.is_empty() {
        let bytes = input.as_bytes();
        let mut at = 0;
        while at + 3 <= bytes.len() {
            if &bytes[at..at + 3] == b"1//" {
                let start = at;
                let mut end = at + 3;
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                if end - start > 20 {
                    tokens.push(input[start..end].to_owned());
                }
                at = end;
            } else {
                at += 1;
            }
        }
    }
    let mut seen_set = HashSet::with_capacity(tokens.len());
    let mut seen = Vec::with_capacity(tokens.len());
    for token in tokens {
        let token = token.trim().to_owned();
        if !token.is_empty() && seen_set.insert(token.clone()) {
            seen.push(token);
        }
    }
    seen
}

fn is_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' || byte == b'/'
}

/// Formats accounts into Antigravity-Manager's pretty JSON array.
pub fn format_export_json(accounts: &[ExportAccount]) -> Result<String, String> {
    serde_json::to_string_pretty(accounts).map_err(|error| format!("生成导出 JSON 失败：{error}"))
}

/// Parses an Antigravity-Manager (or Wonton) JSON export into deduplicated
/// `1//…` refresh-token entries. Accepts `[...]`, `{accounts:[...]}`,
/// `{accounts:{...}}`, `{id:{...}}`, or a single `{email, refresh_token}` object.
pub fn parse_import_entries(input: &str) -> Result<Vec<ImportEntry>, String> {
    let trimmed = input.trim().trim_start_matches('\u{feff}');
    let parsed = serde_json::from_str::<Value>(trimmed)
        .map_err(|_| "JSON 格式无效，请检查文件内容".to_owned())?;

    let mut raw_items: Vec<&Value> = Vec::new();
    match &parsed {
        Value::Array(items) => raw_items.extend(items.iter()),
        Value::Object(map) => {
            if extract_refresh_token(&parsed).is_some() {
                raw_items.push(&parsed);
            } else if let Some(accounts) = map.get("accounts") {
                match accounts {
                    Value::Array(items) => raw_items.extend(items.iter()),
                    Value::Object(inner) => raw_items.extend(inner.values()),
                    _ => {}
                }
            } else {
                raw_items.extend(map.values());
            }
        }
        _ => {}
    }

    let mut entries: Vec<ImportEntry> = Vec::new();
    let mut index_by_token: HashMap<String, usize> = HashMap::new();
    for item in raw_items {
        let Some(token) = extract_refresh_token(item) else {
            continue;
        };
        let email = extract_email_hint(item);
        if let Some(&idx) = index_by_token.get(&token) {
            if entries[idx].email.is_none() {
                entries[idx].email = email;
            }
            continue;
        }
        index_by_token.insert(token.clone(), entries.len());
        entries.push(ImportEntry {
            email,
            refresh_token: token,
        });
    }

    if entries.is_empty() {
        return Err("未找到有效账号或 refresh_token（需以 1// 开头）".to_owned());
    }
    Ok(entries)
}

fn extract_refresh_token(item: &Value) -> Option<String> {
    let raw = item
        .get("refresh_token")
        .and_then(Value::as_str)
        .or_else(|| {
            item.get("token")
                .and_then(|token| token.get("refresh_token"))
                .and_then(Value::as_str)
        })?;
    let trimmed = raw.trim();
    trimmed.starts_with("1//").then(|| trimmed.to_owned())
}

fn extract_email_hint(item: &Value) -> Option<String> {
    let raw = item
        .get("email")
        .and_then(Value::as_str)
        .or_else(|| item.get("name").and_then(Value::as_str))?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(super) fn parse_tokens_body(body: &str) -> Result<Tokens, String> {
    let root: Value = serde_json::from_str(body).map_err(|e| format!("响应不是 JSON：{e}"))?;
    if let Some(error) = root.get("error").and_then(Value::as_str) {
        return Err(format!("Google 返回 {error}"));
    }
    let access_token = root
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "响应里没有 access_token".to_owned())?
        .to_owned();
    let expires_in = root
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(3600)
        .clamp(0, 365 * 86_400);
    Ok(Tokens {
        access_token,
        refresh_token: root
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_owned),
        expires_at: (nsh_core::time::unix_ms() as i64)
            .saturating_add(expires_in.saturating_mul(1000)),
    })
}

/// The account's e-mail from the userinfo payload.
pub fn parse_email(body: &str) -> Result<String, String> {
    let root: Value = serde_json::from_str(body).map_err(|e| format!("响应不是 JSON：{e}"))?;
    root.get("email")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "响应里没有 email".to_owned())
}

/// Extracts a safe, bounded OAuth error summary without leaking raw response bodies.
pub(super) fn sanitize_oauth_error(status: u16, body: &str) -> String {
    let truncate_safe = |raw: &str, max_chars: usize| -> String {
        let cleaned: String = raw
            .chars()
            .filter(|c| !c.is_control() || *c == ' ')
            .take(max_chars)
            .collect();
        cleaned.trim().to_owned()
    };

    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(body) {
        let err_code = map
            .get("error")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.get("status").and_then(Value::as_str).map(str::to_owned))
            })
            .map(|s| truncate_safe(&s, 64))
            .filter(|s| !s.is_empty());
        let err_desc = map
            .get("error_description")
            .and_then(Value::as_str)
            .map(|s| truncate_safe(s, 120))
            .filter(|s| !s.is_empty());
        return match (err_code, err_desc) {
            (Some(code), Some(desc)) => format!("HTTP {status} ({code}: {desc})"),
            (Some(code), None) => format!("HTTP {status} ({code})"),
            (None, Some(desc)) => format!("HTTP {status} ({desc})"),
            (None, None) => format!("HTTP {status}"),
        };
    }

    format!("HTTP {status}")
}

/// Exchanges an authorization code for tokens (with optional S256 PKCE verifier).
pub async fn exchange_code_with_pkce(
    code: &str,
    redirect_uri: &str,
    code_verifier: Option<&str>,
    proxy: ProxyConfig,
) -> Result<Tokens, String> {
    let mut params = vec![
        ("client_id", OAUTH_CLIENT_ID),
        ("client_secret", OAUTH_CLIENT_SECRET),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("grant_type", "authorization_code"),
    ];
    if let Some(verifier) = code_verifier {
        params.push(("code_verifier", verifier));
    }
    let body = params
        .iter()
        .map(|(key, value)| format!("{key}={}", percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let (status, text) = send(
        "POST",
        TOKEN_URL.to_owned(),
        FORM_HEADERS,
        Some(body),
        proxy,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "换取令牌失败：{}",
            sanitize_oauth_error(status, &text)
        ));
    }
    let tokens = parse_tokens_body(&text)?;
    if tokens.refresh_token.is_none() {
        return Err("Google 没有返回 refresh_token，请重新授权".to_owned());
    }
    Ok(tokens)
}

/// Renews an access token from the account's refresh token.
pub async fn refresh(refresh_token: &str, proxy: ProxyConfig) -> Result<Tokens, String> {
    let body = [
        ("client_id", OAUTH_CLIENT_ID),
        ("client_secret", OAUTH_CLIENT_SECRET),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ]
    .iter()
    .map(|(key, value)| format!("{key}={}", percent_encode(value)))
    .collect::<Vec<_>>()
    .join("&");
    let (status, text) = send(
        "POST",
        TOKEN_URL.to_owned(),
        FORM_HEADERS,
        Some(body),
        proxy,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(format!("续期失败：{}", sanitize_oauth_error(status, &text)));
    }
    parse_tokens_body(&text)
}

/// Renews a refresh token, retrying once after a short backoff on HTTP 429.
pub async fn refresh_with_rate_retry(
    refresh_token: &str,
    proxy: ProxyConfig,
) -> Result<Tokens, String> {
    match refresh(refresh_token, proxy.clone()).await {
        Err(error) if error.contains("HTTP 429") || error.contains("RESOURCE_EXHAUSTED") => {
            timer(Duration::from_millis(1500)).await;
            refresh(refresh_token, proxy).await
        }
        other => other,
    }
}

/// The account's e-mail address.
pub async fn email(access_token: &str, proxy: ProxyConfig) -> Result<String, String> {
    let authorization = format!("Bearer {access_token}");
    let headers = [
        ("Authorization", authorization.as_str()),
        ("User-Agent", USER_AGENT),
    ];
    let (status, text) = send("GET", USERINFO_URL.to_owned(), &headers, None, proxy).await?;
    if !(200..300).contains(&status) {
        return Err(format!("读取账号信息失败：HTTP {status}"));
    }
    parse_email(&text)
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' if at + 3 <= bytes.len() => {
                let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        at += 3;
                    }
                    Err(_) => {
                        out.push(bytes[at]);
                        at += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
