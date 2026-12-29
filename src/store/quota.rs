//! Quota window merging, access-token renewal, and single-account quota refresh.

use nsh_core::time::unix_ms;

use super::persistence::save;
use super::state::{
    Account, account_by_id, is_account_refreshing, proxy, set_account_refreshing,
    switching_account_id, update_account,
};
use crate::google::{self, ModelQuota};

/// An access token is renewed this long before it expires.
const TOKEN_SKEW_MS: i64 = 15 * 60 * 1000;

fn unexpired_reset(reset: &Option<String>, now_ms: i64) -> Option<String> {
    reset.as_ref().and_then(|ts| {
        crate::format::parse_rfc3339(ts)
            .filter(|&at| at > now_ms)
            .map(|_| ts.clone())
    })
}

pub(super) fn merge_quota_models(
    prev_models: &[ModelQuota],
    mut next_models: Vec<ModelQuota>,
    now_ms: i64,
) -> Vec<ModelQuota> {
    for row in &mut next_models {
        let prev = prev_models.iter().find(|m| m.name == row.name).or_else(|| {
            prev_models
                .iter()
                .find(|m| google::same_quota_bucket(&m.name, &row.name))
        });
        if let Some(prev) = prev {
            if !row.is_weekly_only
                && row.weekly_remaining.is_none()
                && prev.weekly_remaining.is_some()
                && unexpired_reset(&prev.weekly_reset, now_ms).is_some()
            {
                row.weekly_remaining = prev.weekly_remaining;
                row.weekly_reset = prev.weekly_reset.clone();
            } else if row.is_weekly_only
                && !prev.is_weekly_only
                && !row.name.to_lowercase().contains("argon")
                && unexpired_reset(&prev.reset, now_ms).is_some()
            {
                row.remaining = prev.remaining;
                row.reset = prev.reset.clone();
                row.is_weekly_only = false;
            }

            if row.reset.is_none() {
                if row.is_weekly_only {
                    row.reset = unexpired_reset(&prev.weekly_reset, now_ms)
                        .or_else(|| unexpired_reset(&prev.reset, now_ms));
                } else if !prev.is_weekly_only {
                    row.reset = unexpired_reset(&prev.reset, now_ms);
                }
            }
            if (row.is_weekly_only || row.weekly_remaining.is_some()) && row.weekly_reset.is_none()
            {
                row.weekly_reset = unexpired_reset(&prev.weekly_reset, now_ms);
                if row.is_weekly_only && row.reset.is_none() {
                    row.reset = row.weekly_reset.clone();
                }
            }
        }
    }
    next_models
}

fn set_quota(id: u32, snapshot: google::AccountQuotaSnapshot) {
    let now_ms = unix_ms() as i64;
    update_account(id, |account| {
        account.models = merge_quota_models(&account.models, snapshot.models, now_ms);
        if let Some(tier) = snapshot.tier {
            account.tier = Some(tier);
        }
        account.fetched_at = Some(now_ms);
        account.error = None;
        account.needs_login = false;
    });
    save();
}

fn set_error(id: u32, error: String, needs_login: bool) {
    update_account(id, |account| {
        account.error = Some(error);
        account.needs_login = needs_login;
        if needs_login {
            account.access_token = None;
        }
    });
}

pub(super) fn set_token(id: u32, tokens: google::Tokens) {
    update_account(id, |account| {
        account.access_token = Some(tokens.access_token);
        account.expires_at = tokens.expires_at;
    });
}

/// A usable access token for `account`, renewing it when it is close to
/// expiry. Writes the renewed token to the state.
pub(super) async fn access_token(account: &Account) -> Result<String, String> {
    let valid_for = account.expires_at.saturating_sub(unix_ms() as i64);
    if let Some(token) = &account.access_token
        && valid_for > TOKEN_SKEW_MS
    {
        return Ok(token.clone());
    }
    let tokens = google::refresh(&account.refresh_token, proxy()).await?;
    let access = tokens.access_token.clone();
    set_token(account.id, tokens);
    Ok(access)
}

pub(super) fn is_dead_token(error: &str) -> bool {
    error.contains("invalid_grant")
        || error.contains("unauthorized_client")
        || (error.contains("HTTP 401") && !error.contains("经代理") && !error.contains("proxy"))
}

/// Refreshes one account only when it is not already refreshing or switching.
pub(super) async fn refresh_account_if_idle(id: u32) {
    if is_account_refreshing(id) || switching_account_id() == Some(id) {
        return;
    }
    refresh_account(id).await;
}

/// Reads one account's quota and writes it; the last step of every add, and
/// what the refresh commands do.
pub(super) async fn refresh_account(id: u32) {
    if switching_account_id() == Some(id) {
        return;
    }
    let Some(account) = account_by_id(id) else {
        set_account_refreshing(id, false);
        return;
    };
    set_account_refreshing(id, true);
    let token = match access_token(&account).await {
        Ok(token) => token,
        Err(error) => {
            if switching_account_id() != Some(id) {
                set_error(id, error.clone(), is_dead_token(&error));
            }
            set_account_refreshing(id, false);
            return;
        }
    };
    match google::quota(&token, proxy()).await {
        Ok(snapshot) => {
            if switching_account_id() != Some(id) {
                set_quota(id, snapshot);
            }
        }
        Err(error) => {
            if switching_account_id() != Some(id) {
                set_error(id, error, false);
            }
        }
    }
    set_account_refreshing(id, false);
}
