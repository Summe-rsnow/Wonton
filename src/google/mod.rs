//! Google OAuth and the Antigravity quota endpoint.
//!
//! Pure parsing and quota summarization are separated from HTTP transport so
//! `cargo test` covers them deterministically without a network.

mod http;
mod oauth;
mod quota_parse;
mod quota_summary;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub use http::{quota, test_proxy};
#[cfg(test)]
pub use oauth::auth_url;
pub use oauth::{
    auth_url_with_pkce, callback_query, email, exchange_code_with_pkce, format_export_json,
    generate_pkce_pair, parse_import_entries, parse_tokens, refresh, refresh_with_rate_retry,
};
pub(crate) use quota_summary::same_quota_bucket;
pub use quota_summary::summarize_quotas;

/// A Google token response.
#[derive(Debug, Clone, PartialEq)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: i64,
}

/// Parsed query from the local OAuth callback endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthCallback {
    Code {
        code: String,
        state: Option<String>,
    },
    Error {
        error: String,
        state: Option<String>,
    },
}

/// One quota pool's remaining quota, supporting both 5H and weekly windows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelQuota {
    pub name: String,
    pub remaining: f32,
    #[serde(default)]
    pub reset: Option<String>,
    #[serde(default)]
    pub weekly_remaining: Option<f32>,
    #[serde(default)]
    pub weekly_reset: Option<String>,
    #[serde(default)]
    pub is_weekly_only: bool,
}

/// Authoritative account subscription tier reported by `loadCodeAssist`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountTier {
    Free,
    Pro,
    Ultra,
}

impl AccountTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ultra => "ULTRA",
            Self::Pro => "PRO",
            Self::Free => "FREE",
        }
    }
}

/// Result of refreshing an account's subscription tier and summarized quotas.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountQuotaSnapshot {
    pub tier: Option<AccountTier>,
    pub models: Vec<ModelQuota>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SummaryBucket {
    pub bucket_id: String,
    pub window: String,
    pub display_name: String,
    pub description: String,
    pub remaining_fraction: f32,
    pub reset_time: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SummaryGroup {
    pub display_name: String,
    pub description: String,
    pub buckets: Vec<SummaryBucket>,
}

/// One entry in Antigravity-Manager's JSON export (`[{email, refresh_token}]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportAccount {
    pub email: String,
    pub refresh_token: String,
}

/// One candidate account parsed from an imported JSON file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEntry {
    pub email: Option<String>,
    pub refresh_token: String,
}
