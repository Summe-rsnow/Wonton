//! The app's state: accounts, quotas, the proxy target and the notice line.
//! All reactive signals stay private inside `state`; views read and mutate
//! state strictly through pure getter and command functions.

mod actions;
mod crypto;
mod persistence;
mod quota;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use actions::{
    add_account_by_oauth, add_tokens, check_for_updates_action, export_accounts_action,
    import_accounts_action, import_local, launch_account_target, launch_target_app,
    refresh_account_now, refresh_all, refresh_selected_or_all, test_proxy_action,
};
pub(crate) use bento::shell::NoticeTone as Tone;
#[cfg(test)]
pub(crate) use bento::shell::ThemeMode;
#[cfg(test)]
pub(crate) use persistence::seed_storage_entry_for_test;
pub(crate) use persistence::{
    load, load_without_os_autostart, seed_headless_storage_entry_for_test,
    seed_headless_storage_entry_with_proxy_for_test,
};
#[cfg(test)]
pub(crate) use state::{clear_taskbar_progress, set_busy, set_taskbar_progress};
pub(crate) use state::{
    account_by_id, account_card_view_at, account_count, account_ids, all_selected,
    available_update, busy, clear_notice, clear_selection, close_behavior, import_progress,
    is_any_refreshing, is_selected, launch_args, notice, proxy, proxy_testing, remove_accounts,
    reorder_account, selected_account_ids, selected_count, set_close_behavior, set_launch_args,
    set_main_window, set_notice, set_proxy, set_proxy_enabled, set_theme_mode, some_selected,
    switching_account_id, theme_mode, toggle_select, toggle_select_all, update_status,
};
