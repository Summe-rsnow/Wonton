//! Persisted state serialization, startup loading, v1->v2 migration, and test seeding.

use bento::shell::{CloseBehavior, ThemeMode};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use nsh_core::time::unix_ms;
use serde::{Deserialize, Deserializer, Serialize};

use super::crypto::{STORAGE_KEY, decode_storage_with_migration, encode_storage};
use super::state::{Account, Tone, is_storage_locked, set_notice, set_storage_locked, state};

pub(super) const STORAGE_KEY_CORRUPT_BACKUP: &str = "wonton.state.v1.corrupt.backup";
use crate::google::{self, AccountTier, ModelQuota};
use crate::launch::{LaunchArgsConfig, ProxyConfig};

fn default_true() -> bool {
    true
}

/// A saved account: what survives a restart. Tokens of the current session
/// are not saved.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Saved {
    #[serde(default)]
    pub(super) accounts: Vec<SavedAccount>,
    #[serde(default)]
    pub(super) proxy: SavedProxy,
    #[serde(default)]
    pub(super) launch_args: LaunchArgsConfig,
    #[serde(default)]
    pub(super) theme: ThemeMode,
    #[serde(default)]
    pub(super) close_behavior: CloseBehavior,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_used_email: Option<String>,
}

fn deserialize_tier_compat<'de, D>(deserializer: D) -> Result<Option<AccountTier>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw: Option<String> = Option::deserialize(deserializer)?;
    Ok(raw.and_then(|value| match value.as_str() {
        "Free" => Some(AccountTier::Free),
        "Pro" => Some(AccountTier::Pro),
        "Ultra" => Some(AccountTier::Ultra),
        _ => None,
    }))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedAccount {
    pub(super) email: String,
    pub(super) refresh_token: String,
    #[serde(default, deserialize_with = "deserialize_tier_compat")]
    pub(super) tier: Option<AccountTier>,
    #[serde(default)]
    pub(super) models: Vec<ModelQuota>,
    #[serde(default)]
    pub(super) fetched_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedProxy {
    #[serde(default = "default_true")]
    pub(super) enabled: bool,
    pub(super) protocol: String,
    pub(super) host: String,
    pub(super) port: u16,
}

impl Default for SavedProxy {
    fn default() -> Self {
        let proxy = ProxyConfig::default();
        Self {
            enabled: proxy.enabled,
            protocol: proxy.protocol,
            host: proxy.host,
            port: proxy.port,
        }
    }
}

/// Reads the saved accounts, proxy, theme, and close preference, once, when the app starts.
pub(crate) fn load() {
    bento::shell::init_autostart("com.xcmm.wonton", Some("Wonton"));
    load_without_os_autostart();
}

/// Reads persisted app state without querying the OS autostart registry (used by headless tests).
pub(crate) fn load_without_os_autostart() {
    super::keymap::load_persisted_keymap();
    let Some(raw) = Storage::get_item(STORAGE_KEY) else {
        set_storage_locked(false);
        set_color_scheme(Appearance::System);
        return;
    };
    let Some(decoded) = decode_storage_with_migration(&raw) else {
        backup_corrupt_storage(&raw, "无法解密本地状态");
        set_storage_locked(true);
        set_color_scheme(Appearance::System);
        return;
    };
    let Ok(saved) = serde_json::from_str::<Saved>(&decoded.json) else {
        backup_corrupt_storage(&raw, "解析本地状态 JSON 失败");
        set_storage_locked(true);
        set_color_scheme(Appearance::System);
        return;
    };
    set_storage_locked(false);
    let loaded_theme = saved.theme;
    let loaded_close_behavior = saved.close_behavior;
    let loaded_launch_args = saved.launch_args;
    let loaded_last_used_email = saved.last_used_email.and_then(|email| {
        let trimmed = email.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    });
    state().update(|state| {
        for account in saved.accounts {
            let id = state.next_id;
            state.next_id += 1;
            let models = if account.models.is_empty() {
                Vec::new()
            } else {
                google::summarize_quotas(&account.models)
            };
            state.accounts.push(Account {
                id,
                email: account.email,
                refresh_token: account.refresh_token,
                tier: account.tier,
                models,
                fetched_at: account.fetched_at,
                error: None,
                needs_login: false,
                access_token: None,
                expires_at: 0,
            });
        }
        state.proxy = ProxyConfig {
            enabled: saved.proxy.enabled,
            protocol: "http".to_owned(),
            host: saved.proxy.host,
            port: saved.proxy.port,
        };
        state.launch_args = loaded_launch_args;
        state.theme = loaded_theme;
        state.close_behavior = loaded_close_behavior;
        state.last_used_email = loaded_last_used_email;
    });
    set_color_scheme(loaded_theme.to_appearance());
    if decoded.needs_migration {
        let _ = save();
    }
}

fn backup_corrupt_storage(raw: &str, reason: &str) {
    log::error!("{reason}，已锁定保存以防覆盖原数据");
    if Storage::get_item(STORAGE_KEY_CORRUPT_BACKUP).is_none()
        && let Err(err) = Storage::set_item(STORAGE_KEY_CORRUPT_BACKUP, raw.to_owned())
    {
        log::error!("备份损坏的本地存储失败：{err}");
    }
    set_notice(
        format!("{reason}，已备份原数据并暂停自动保存以免覆盖"),
        Tone::Bad,
    );
}

/// Writes the accounts, proxy, theme, and close preference to storage,
/// surfacing any persistence failure to the user.
pub(super) fn save() -> bool {
    if is_storage_locked() {
        log::error!("本地存储处于损坏锁定状态，拒绝覆盖 {STORAGE_KEY}");
        set_notice("本地存储无法读取，已暂停保存以防覆盖原数据", Tone::Bad);
        return false;
    }
    let saved = state().with(|state| Saved {
        accounts: state
            .accounts
            .iter()
            .map(|account| SavedAccount {
                email: account.email.clone(),
                refresh_token: account.refresh_token.clone(),
                tier: account.tier,
                models: account.models.clone(),
                fetched_at: account.fetched_at,
            })
            .collect(),
        proxy: SavedProxy {
            enabled: state.proxy.enabled,
            protocol: state.proxy.protocol.clone(),
            host: state.proxy.host.clone(),
            port: state.proxy.port,
        },
        launch_args: state.launch_args.clone(),
        theme: state.theme,
        close_behavior: state.close_behavior,
        last_used_email: state.last_used_email.clone(),
    });
    let json = match serde_json::to_string(&saved) {
        Ok(json) => json,
        Err(err) => {
            log::error!("序列化本地状态失败：{err}");
            set_notice(format!("保存本地状态失败：{err}"), Tone::Bad);
            return false;
        }
    };
    let Some(encoded) = encode_storage(&json) else {
        log::error!("加密本地状态失败");
        set_notice("保存本地状态失败：无法加密数据", Tone::Bad);
        return false;
    };
    if let Err(err) = Storage::set_item(STORAGE_KEY, encoded) {
        log::error!("写入本地存储失败：{err}");
        set_notice(format!("保存本地状态失败：{err}"), Tone::Bad);
        return false;
    }
    true
}

fn encode_seed_storage_entry_with_proxy(
    accounts: Vec<(&str, AccountTier, Vec<ModelQuota>, Option<i64>)>,
    proxy: SavedProxy,
    theme: ThemeMode,
    last_used_email: Option<&str>,
) -> (String, String) {
    let saved = Saved {
        accounts: accounts
            .into_iter()
            .enumerate()
            .map(|(idx, (email, tier, models, fetched_at))| SavedAccount {
                email: email.to_owned(),
                refresh_token: format!("1//demo_{idx}"),
                tier: Some(tier),
                models,
                fetched_at,
            })
            .collect(),
        proxy,
        launch_args: LaunchArgsConfig::default(),
        theme,
        close_behavior: CloseBehavior::Ask,
        last_used_email: last_used_email.map(str::to_owned),
    };
    let json = serde_json::to_string(&saved).expect("saved json");
    let encoded = encode_storage(&json).expect("encoded");
    (STORAGE_KEY.to_owned(), encoded)
}

#[cfg(test)]
fn encode_seed_storage_entry(
    accounts: Vec<(&str, AccountTier, Vec<ModelQuota>, Option<i64>)>,
    theme: ThemeMode,
    last_used_email: Option<&str>,
) -> (String, String) {
    encode_seed_storage_entry_with_proxy(accounts, SavedProxy::default(), theme, last_used_email)
}

#[cfg(test)]
pub(crate) fn seed_storage_entry_for_test(
    accounts: Vec<(&str, AccountTier, Vec<ModelQuota>, Option<i64>)>,
    theme: ThemeMode,
) -> (String, String) {
    encode_seed_storage_entry(accounts, theme, None)
}

#[cfg(test)]
pub(crate) fn seed_storage_entry_with_last_used_for_test(
    accounts: Vec<(&str, AccountTier, Vec<ModelQuota>, Option<i64>)>,
    theme: ThemeMode,
    last_used_email: Option<&str>,
) -> (String, String) {
    encode_seed_storage_entry(accounts, theme, last_used_email)
}

pub(crate) fn seed_headless_storage_entry_for_test(
    accounts: &[(&str, &str)],
    last_used_email: Option<&str>,
) -> (String, String) {
    let def = SavedProxy::default();
    seed_headless_storage_entry_with_proxy_for_test(
        accounts,
        def.enabled,
        &def.host,
        def.port,
        last_used_email,
    )
}

pub(crate) fn seed_headless_storage_entry_with_proxy_for_test(
    accounts: &[(&str, &str)],
    proxy_enabled: bool,
    proxy_host: &str,
    proxy_port: u16,
    last_used_email: Option<&str>,
) -> (String, String) {
    let now = unix_ms() as i64;
    let items = accounts
        .iter()
        .map(|(email, tier_name)| {
            let tier = match tier_name.trim().to_ascii_lowercase().as_str() {
                "ultra" => AccountTier::Ultra,
                "pro" => AccountTier::Pro,
                _ => AccountTier::Free,
            };
            let models = vec![ModelQuota {
                name: "Gemini".to_owned(),
                remaining: 0.9,
                reset: None,
                weekly_remaining: Some(0.95),
                weekly_reset: None,
                is_weekly_only: false,
            }];
            (*email, tier, models, Some(now))
        })
        .collect();
    encode_seed_storage_entry_with_proxy(
        items,
        SavedProxy {
            enabled: proxy_enabled,
            protocol: "http".to_owned(),
            host: proxy_host.to_owned(),
            port: proxy_port,
        },
        ThemeMode::Light,
        last_used_email,
    )
}
