//! Private global store state, window slot, and pure getters/commands.

use nsh_core::prelude::*;

use bento::shell::Notice;
use bento::shell::NoticeCenter;
pub(super) use bento::shell::{CloseBehavior, NoticeTone as Tone, ThemeMode};
use bento::updater::{ReleaseInfo, UpdateStatus};

use super::persistence::save;
use crate::google::{self, AccountTier, ModelQuota};
use crate::launch::{LaunchArgsConfig, ProxyConfig};

/// An account as the screen shows it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Account {
    pub(crate) id: u32,
    pub(crate) email: String,
    pub(crate) refresh_token: String,
    pub(crate) tier: Option<AccountTier>,
    pub(crate) models: Vec<ModelQuota>,
    pub(crate) fetched_at: Option<i64>,
    pub(crate) error: Option<String>,
    pub(crate) needs_login: bool,
    /// The session's access token: never saved.
    pub(crate) access_token: Option<String>,
    pub(crate) expires_at: i64,
}

/// UI-facing projection of an [`Account`], omitting credentials so token
/// renewals do not trigger unnecessary card re-evaluations.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AccountCardView {
    pub(crate) id: u32,
    pub(crate) email: String,
    pub(crate) tier: Option<AccountTier>,
    pub(crate) models: Vec<ModelQuota>,
    pub(crate) fetched_at: Option<i64>,
    pub(crate) error: Option<String>,
    pub(crate) needs_login: bool,
    pub(crate) refreshing: bool,
    pub(crate) is_last_used: bool,
}

/// Progress of an in-flight batch JSON import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportProgress {
    pub(crate) current: usize,
    pub(crate) total: usize,
    pub(crate) success: usize,
    pub(crate) failed: usize,
    pub(crate) current_email: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct State {
    pub(super) accounts: Vec<Account>,
    pub(super) next_id: u32,
    pub(super) proxy: ProxyConfig,
    pub(super) launch_args: LaunchArgsConfig,
    pub(super) theme: ThemeMode,
    pub(super) close_behavior: CloseBehavior,
    pub(super) last_used_email: Option<String>,
    pub(super) busy: bool,
    pub(super) proxy_testing: bool,
    pub(super) switching_account_id: Option<u32>,
    pub(super) refreshing_ids: Vec<u32>,
    pub(super) selected_ids: Vec<u32>,
    pub(super) import_progress: Option<ImportProgress>,
    pub(super) update_status: UpdateStatus,
}

impl Default for State {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            next_id: 1,
            proxy: ProxyConfig::default(),
            launch_args: LaunchArgsConfig::default(),
            theme: ThemeMode::System,
            close_behavior: CloseBehavior::Ask,
            last_used_email: None,
            busy: false,
            proxy_testing: false,
            switching_account_id: None,
            refreshing_ids: Vec::new(),
            selected_ids: Vec::new(),
            import_progress: None,
            update_status: UpdateStatus::Idle,
        }
    }
}

pub(super) fn state() -> Signal<State> {
    global::<State>()
}

#[derive(Clone, Default)]
struct MainWindowSlot(Option<nsh_core::element::desktop::WindowRef>);

#[derive(Clone, Default)]
struct SearchQuerySlot(String);

#[derive(Clone, Default)]
struct ProxyDraftSlot(Option<(String, String)>);

#[derive(Clone, Default)]
struct StorageLockedSlot(bool);

pub(super) fn is_storage_locked() -> bool {
    try_global::<StorageLockedSlot>()
        .map(|slot| slot.with_untracked(|s| s.0))
        .unwrap_or(false)
}

pub(super) fn set_storage_locked(locked: bool) {
    global::<StorageLockedSlot>().set(StorageLockedSlot(locked));
}

fn proxy_draft_slot() -> Signal<ProxyDraftSlot> {
    global::<ProxyDraftSlot>()
}

/// Tracks unsaved host/port edits from the proxy toolbar without invalidating
/// unrelated `State` subscribers (such as tray or account list).
pub(crate) fn set_proxy_draft_fields(host: &str, port: &str) {
    let trimmed_host = host.trim().to_owned();
    let trimmed_port = port.trim().to_owned();
    let matches_saved = state().with_untracked(|state| {
        state.proxy.host == trimmed_host && state.proxy.port.to_string() == trimmed_port
    });
    if matches_saved {
        proxy_draft_slot().set(ProxyDraftSlot(None));
    } else {
        proxy_draft_slot().set(ProxyDraftSlot(Some((trimmed_host, trimmed_port))));
    }
}

/// Whether the proxy toolbar currently holds unsaved host/port edits (tracked where read).
pub(crate) fn proxy_is_dirty() -> bool {
    proxy_draft_slot().with(|slot| slot.0.is_some())
}

pub(super) fn clear_proxy_draft() {
    proxy_draft_slot().set(ProxyDraftSlot(None));
}

/// Validates and persists any pending unsaved host/port draft when proxy mode is enabled.
/// Prevents actions (launch, switch, refresh, add/import) from silently using a stale saved proxy.
pub(crate) fn commit_proxy_draft_if_dirty() -> Result<ProxyConfig, String> {
    let saved = state().with_untracked(|state| state.proxy.clone());
    let Some((host, port_text)) = proxy_draft_slot().with_untracked(|slot| slot.0.clone()) else {
        saved.validate()?;
        return Ok(saved);
    };
    if !saved.enabled {
        return Ok(saved);
    }
    let candidate = ProxyConfig {
        enabled: saved.enabled,
        protocol: "http".to_owned(),
        host,
        port: port_text.parse::<u16>().unwrap_or(0),
    };
    candidate.validate()?;
    if !set_proxy(candidate.clone()) {
        return Err("保存代理设置失败".to_owned());
    }
    Ok(candidate)
}

fn search_slot() -> Signal<SearchQuerySlot> {
    global::<SearchQuerySlot>()
}

/// Active case-insensitive email filter for the account list (tracked where read).
pub(crate) fn search_query() -> String {
    search_slot().with(|slot| slot.0.clone())
}

pub(crate) fn search_query_untracked() -> String {
    search_slot().with_untracked(|slot| slot.0.clone())
}

pub(crate) fn set_search_query(query: &str) {
    search_slot().set(SearchQuerySlot(query.to_owned()));
}

pub(crate) fn clear_search_query() {
    search_slot().set(SearchQuerySlot(String::new()));
}

/// Registers the active main desktop window handle so background store actions
/// (batch refresh / import) can report taskbar progress on `Target::Own`.
pub(crate) fn set_main_window(window: nsh_core::element::desktop::WindowRef) {
    global::<MainWindowSlot>().set(MainWindowSlot(Some(window)));
}

pub(crate) fn set_taskbar_progress(state: bento::shell::WindowProgressState, value: Option<f32>) {
    if let Some(window) =
        try_global::<MainWindowSlot>().and_then(|s| s.with_untracked(|slot| slot.0.clone()))
    {
        bento::shell::set_window_progress(&window, state, value);
    }
}

pub(crate) fn clear_taskbar_progress() {
    if let Some(window) =
        try_global::<MainWindowSlot>().and_then(|s| s.with_untracked(|slot| slot.0.clone()))
    {
        bento::shell::clear_window_progress(&window);
    }
}

/// The accounts' ids, in order (tracked where it is read).
pub(crate) fn account_ids() -> Vec<u32> {
    state().with(|state| state.accounts.iter().map(|account| account.id).collect())
}

/// Account ids matching the active [`search_query()`] filter (tracked where read).
pub(crate) fn filtered_account_ids() -> Vec<u32> {
    let query = search_query().trim().to_ascii_lowercase();
    state().with(|state| {
        state
            .accounts
            .iter()
            .filter(|account| {
                query.is_empty() || account.email.to_ascii_lowercase().contains(&query)
            })
            .map(|account| account.id)
            .collect()
    })
}

/// How many accounts match the active [`search_query()`] filter (tracked where read).
pub(crate) fn filtered_account_count() -> usize {
    let query = search_query().trim().to_ascii_lowercase();
    if query.is_empty() {
        return account_count();
    }
    state().with(|state| {
        state
            .accounts
            .iter()
            .filter(|account| account.email.to_ascii_lowercase().contains(&query))
            .count()
    })
}

/// How many accounts there are (tracked where it is read).
pub(crate) fn account_count() -> usize {
    state().with(|state| state.accounts.len())
}

/// One account, or none once it is removed (tracked where it is read).
pub(crate) fn account_by_id(id: u32) -> Option<Account> {
    state().with(|state| {
        state
            .accounts
            .iter()
            .find(|account| account.id == id)
            .cloned()
    })
}

fn project_card_view(state: &State, account: &Account) -> AccountCardView {
    let refreshing = state.refreshing_ids.contains(&account.id);
    let last_used = state.last_used_email.as_deref();
    AccountCardView {
        id: account.id,
        email: account.email.clone(),
        tier: account.tier,
        models: account.models.clone(),
        fetched_at: account.fetched_at,
        error: account.error.clone(),
        needs_login: account.needs_login,
        refreshing,
        is_last_used: last_used.is_some_and(|e| e.eq_ignore_ascii_case(&account.email)),
    }
}

/// UI-only projection for an account card by id (tracked where it is read).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn account_card_view(id: u32) -> Option<AccountCardView> {
    state().with(|state| {
        state
            .accounts
            .iter()
            .find(|account| account.id == id)
            .map(|account| project_card_view(state, account))
    })
}

/// UI-only projection for the filtered account card at `index` (used by `list`).
pub(crate) fn filtered_account_card_view_at(index: usize) -> Option<AccountCardView> {
    let query = search_query().trim().to_ascii_lowercase();
    state().with(|state| {
        if query.is_empty() {
            state
                .accounts
                .get(index)
                .map(|account| project_card_view(state, account))
        } else {
            state
                .accounts
                .iter()
                .filter(|account| account.email.to_ascii_lowercase().contains(&query))
                .nth(index)
                .map(|account| project_card_view(state, account))
        }
    })
}

/// Test-only helper to push a live quota update onto a mounted account without altering list order.
pub(crate) fn apply_quota_update_for_test(
    email: &str,
    remaining: f32,
    weekly_remaining: Option<f32>,
    reset: Option<&str>,
    error: Option<&str>,
) {
    let now_ms = nsh_core::time::unix_ms() as i64;
    state().update(|state| {
        if let Some(account) = state
            .accounts
            .iter_mut()
            .find(|a| a.email.eq_ignore_ascii_case(email))
        {
            state.refreshing_ids.retain(|id| *id != account.id);
            if let Some(err) = error {
                account.error = Some(err.to_owned());
            } else {
                account.error = None;
                account.needs_login = false;
                account.fetched_at = Some(now_ms);
                if account.models.is_empty() {
                    account.models.push(ModelQuota {
                        name: "Gemini".to_owned(),
                        remaining,
                        reset: reset.map(str::to_owned),
                        weekly_remaining,
                        weekly_reset: None,
                        is_weekly_only: false,
                    });
                } else {
                    for model in &mut account.models {
                        model.remaining = remaining;
                        if let Some(w) = weekly_remaining {
                            model.weekly_remaining = Some(w);
                        }
                        if let Some(r) = reset {
                            model.reset = Some(r.to_owned());
                        }
                    }
                }
            }
        }
    });
}

/// Records `email` as the most recently launched/switched account and persists it.
pub(crate) fn mark_last_used_account(email: &str) {
    let trimmed = email.trim();
    if trimmed.is_empty() {
        return;
    }
    state().update(|state| state.last_used_email = Some(trimmed.to_owned()));
    save();
}

/// Returns the email of the last launched/switched account, if any (tracked where read).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn last_used_email() -> Option<String> {
    state().with(|state| state.last_used_email.clone())
}

/// The selected appearance preference (`system`, `light`, or `dark`).
pub(crate) fn theme_mode() -> ThemeMode {
    state().with(|state| state.theme)
}

/// Applies and persists the color scheme mode.
pub(crate) fn set_theme_mode(mode: ThemeMode) {
    state().update(|state| state.theme = mode);
    set_color_scheme(mode.to_appearance());
    save();
}

/// What clicking the window close button does (`Ask`, `Tray`, or `Exit`).
pub(crate) fn close_behavior() -> CloseBehavior {
    state().with(|state| state.close_behavior)
}

/// Persists the preferred close button behavior.
pub(crate) fn set_close_behavior(behavior: CloseBehavior) {
    state().update(|state| state.close_behavior = behavior);
    save();
}

/// The proxy the app will hand to Antigravity (tracked where it is read).
pub(crate) fn proxy() -> ProxyConfig {
    state().with(|state| state.proxy.clone())
}

/// The per-target launch arguments handed to Antigravity (tracked where it is read).
pub(crate) fn launch_args() -> LaunchArgsConfig {
    state().with(|state| state.launch_args.clone())
}

/// Persists validated per-target launch arguments.
pub(crate) fn set_launch_args(config: LaunchArgsConfig) {
    state().update(|state| state.launch_args = config);
    save();
}

/// Toggles whether HTTP proxy routing is active, persisting immediately.
pub(crate) fn set_proxy_enabled(enabled: bool) {
    state().update(|state| state.proxy.enabled = enabled);
    if !save() {
        return;
    }
    if enabled {
        set_notice("已启用 HTTP 代理", Tone::Info);
    } else {
        set_notice("已关闭 HTTP 代理（将使用直连）", Tone::Info);
    }
}

/// The notice line, if there is one (tracked where it is read).
pub(crate) fn notice() -> Option<Notice> {
    NoticeCenter::global().current()
}

/// Whether a network operation is running (tracked where it is read).
pub(crate) fn busy() -> bool {
    state().with(|state| state.busy)
}

pub(crate) fn set_notice(text: impl Into<String>, tone: Tone) {
    NoticeCenter::global().notify(text, tone);
}

pub(crate) fn clear_notice() {
    NoticeCenter::global().clear();
}

pub(crate) fn set_busy(busy: bool) {
    state().update(|state| state.busy = busy);
}

pub(crate) fn proxy_testing() -> bool {
    state().with(|state| state.proxy_testing)
}

pub(super) fn set_proxy_testing(testing: bool) {
    state().update(|state| state.proxy_testing = testing);
}

pub(crate) fn switching_account_id() -> Option<u32> {
    state().with(|state| state.switching_account_id)
}

pub(super) fn set_switching_account_id(id: Option<u32>) {
    state().update(|state| state.switching_account_id = id);
}

pub(super) fn is_account_refreshing(id: u32) -> bool {
    state().with(|state| state.refreshing_ids.contains(&id))
}

pub(crate) fn is_any_refreshing() -> bool {
    state().with(|state| !state.refreshing_ids.is_empty())
}

pub(super) fn set_account_refreshing(id: u32, refreshing: bool) {
    state().update(|state| {
        if refreshing {
            if !state.refreshing_ids.contains(&id) {
                state.refreshing_ids.push(id);
            }
        } else {
            state.refreshing_ids.retain(|existing| *existing != id);
        }
    });
}

pub(crate) fn import_progress() -> Option<ImportProgress> {
    state().with(|state| state.import_progress.clone())
}

pub(crate) fn set_import_progress(progress: Option<ImportProgress>) {
    state().update(|state| state.import_progress = progress);
}

pub(crate) fn update_status() -> UpdateStatus {
    state().with(|state| state.update_status.clone())
}

pub(super) fn update_checking() -> bool {
    state().with(|state| matches!(state.update_status, UpdateStatus::Checking))
}

pub(crate) fn available_update() -> Option<ReleaseInfo> {
    state().with(|state| match &state.update_status {
        UpdateStatus::Available(info) => Some(info.clone()),
        _ => None,
    })
}

pub(super) fn set_update_status(status: UpdateStatus) {
    state().update(|state| state.update_status = status);
}

pub(crate) fn selected_count() -> usize {
    state().with(|state| state.selected_ids.len())
}

pub(crate) fn is_selected(id: u32) -> bool {
    state().with(|state| state.selected_ids.contains(&id))
}

pub(crate) fn all_selected() -> bool {
    state().with(|state| {
        !state.accounts.is_empty() && state.selected_ids.len() == state.accounts.len()
    })
}

pub(crate) fn some_selected() -> bool {
    state().with(|state| {
        !state.selected_ids.is_empty() && state.selected_ids.len() < state.accounts.len()
    })
}

pub(crate) fn toggle_select(id: u32) {
    state().update(|state| {
        if let Some(pos) = state
            .selected_ids
            .iter()
            .position(|&selected| selected == id)
        {
            state.selected_ids.remove(pos);
        } else if state.accounts.iter().any(|account| account.id == id) {
            state.selected_ids.push(id);
        }
    });
}

pub(crate) fn toggle_select_all() {
    state().update(|state| {
        if !state.accounts.is_empty() && state.selected_ids.len() == state.accounts.len() {
            state.selected_ids.clear();
        } else {
            state.selected_ids = state.accounts.iter().map(|account| account.id).collect();
        }
    });
}

pub(crate) fn clear_selection() {
    state().update(|state| state.selected_ids.clear());
}

/// Selected account ids in their current list order.
pub(crate) fn selected_account_ids() -> Vec<u32> {
    state().with(filter_selected_account_ids)
}

pub(super) fn filter_selected_account_ids(state: &State) -> Vec<u32> {
    state
        .accounts
        .iter()
        .filter(|account| state.selected_ids.contains(&account.id))
        .map(|account| account.id)
        .collect()
}

/// Accounts formatted for export: a single id, selected ids, or all accounts when none selected.
pub(super) fn export_items(single_id: Option<u32>) -> Vec<google::ExportAccount> {
    state().with(|state| select_export_items(state, single_id))
}

pub(super) fn select_export_items(
    state: &State,
    single_id: Option<u32>,
) -> Vec<google::ExportAccount> {
    let to_item = |account: &Account| google::ExportAccount {
        email: account.email.clone(),
        refresh_token: account.refresh_token.clone(),
    };
    if let Some(id) = single_id {
        return state
            .accounts
            .iter()
            .find(|account| account.id == id)
            .map(to_item)
            .into_iter()
            .collect();
    }
    if state.selected_ids.is_empty() {
        return state.accounts.iter().map(to_item).collect();
    }
    state
        .accounts
        .iter()
        .filter(|account| state.selected_ids.contains(&account.id))
        .map(to_item)
        .collect()
}

/// Saves the proxy the fields describe; the form validates before calling.
pub(crate) fn set_proxy(proxy: ProxyConfig) -> bool {
    state().update(|state| state.proxy = proxy);
    clear_proxy_draft();
    save()
}

/// Removes one or more accounts, and says so, since the rows simply disappear.
pub(crate) fn remove_accounts(ids: &[u32]) {
    if ids.is_empty() {
        return;
    }
    let blocked_switching = switching_account_id().is_some_and(|sid| ids.contains(&sid));
    let mut removed = 0usize;
    state().update(|state| {
        removed = remove_accounts_from_state(state, ids);
    });
    if removed == 0 {
        if blocked_switching {
            set_notice("该账号正在切换中，请稍后再删除", Tone::Info);
        }
        return;
    }
    if !save() {
        return;
    }
    if blocked_switching {
        set_notice(
            format!("已删除 {removed} 个账号（正在切换中的账号已跳过）"),
            Tone::Info,
        );
    } else if removed == 1 {
        set_notice("已删除账号", Tone::Info);
    } else {
        set_notice(format!("已删除 {removed} 个账号"), Tone::Info);
    }
}

pub(super) fn remove_accounts_from_state(state: &mut State, ids: &[u32]) -> usize {
    let before = state.accounts.len();
    let switching = state.switching_account_id;
    let should_remove = |id: u32| ids.contains(&id) && switching != Some(id);
    let clears_last_used = state.last_used_email.as_deref().is_some_and(|last| {
        state
            .accounts
            .iter()
            .any(|account| should_remove(account.id) && account.email.eq_ignore_ascii_case(last))
    });
    state.accounts.retain(|account| !should_remove(account.id));
    state.selected_ids.retain(|selected| {
        !should_remove(*selected) && state.accounts.iter().any(|a| a.id == *selected)
    });
    state.refreshing_ids.retain(|id| !should_remove(*id));
    if clears_last_used {
        state.last_used_email = None;
    }
    before.saturating_sub(state.accounts.len())
}

/// Moves account `id` to `to_index` cleanly and persists the new order.
pub(crate) fn reorder_account(id: u32, to_index: usize) {
    let mut changed = false;
    state().update(|state| {
        changed = move_account_in_list(&mut state.accounts, id, to_index);
    });
    if changed {
        save();
    }
}

pub(super) fn move_account_in_list(accounts: &mut Vec<Account>, id: u32, to_index: usize) -> bool {
    let Some(from_index) = accounts.iter().position(|account| account.id == id) else {
        return false;
    };
    let clamped = to_index.min(accounts.len().saturating_sub(1));
    if from_index == clamped {
        return false;
    }
    let account = accounts.remove(from_index);
    accounts.insert(clamped, account);
    true
}

pub(super) fn update_account(id: u32, change: impl FnOnce(&mut Account)) {
    state().update(|state| {
        if let Some(account) = state.accounts.iter_mut().find(|account| account.id == id) {
            change(account);
        }
    });
}

/// Adds an account that already has a token and an e-mail, at the end.
pub(super) fn insert_account(email: &str, refresh_token: &str) -> u32 {
    let mut id = 0;
    state().update(|state| {
        if let Some(existing) = state.accounts.iter_mut().find(|account| {
            account.email.eq_ignore_ascii_case(email) || account.refresh_token == refresh_token
        }) {
            existing.email = email.to_owned();
            existing.refresh_token = refresh_token.to_owned();
            existing.error = None;
            existing.needs_login = false;
            existing.access_token = None;
            existing.expires_at = 0;
            id = existing.id;
            return;
        }
        id = state.next_id;
        state.next_id += 1;
        state.accounts.push(Account {
            id,
            email: email.to_owned(),
            refresh_token: refresh_token.to_owned(),
            tier: None,
            models: Vec::new(),
            fetched_at: None,
            error: None,
            needs_login: false,
            access_token: None,
            expires_at: 0,
        });
    });
    save();
    id
}
