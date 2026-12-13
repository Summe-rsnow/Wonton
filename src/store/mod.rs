//! The app's state: accounts, quotas, the proxy target and the notice line.
//! All reactive signals stay private inside `state`; views read and mutate
//! state strictly through pure getter and command functions.

mod actions;
mod crypto;
mod keymap;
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
pub(crate) use keymap::{
    desktop_keymap, desktop_keymap_label, is_keymap_recording, rebind_desktop_shortcut,
    replace_desktop_shortcut_conflicts, reset_all_desktop_shortcuts, reset_desktop_shortcut,
    set_keymap_recording, unbind_desktop_shortcut,
};
#[cfg(test)]
pub(crate) use persistence::seed_storage_entry_for_test;
pub(crate) use persistence::{
    load, load_without_os_autostart, seed_headless_storage_entry_for_test,
    seed_headless_storage_entry_with_proxy_for_test,
};
#[cfg(test)]
pub(crate) use state::{clear_taskbar_progress, set_busy, set_taskbar_progress};
pub(crate) use state::{
    account_by_id, account_count, account_ids, all_selected, apply_quota_update_for_test,
    available_update, busy, clear_notice, clear_search_query, clear_selection, close_behavior,
    filtered_account_card_view_at, filtered_account_count, filtered_account_ids, import_progress,
    is_any_refreshing, is_selected, launch_args, notice, proxy, proxy_testing, remove_accounts,
    reorder_account, search_query, search_query_untracked, selected_account_ids, selected_count,
    set_close_behavior, set_launch_args, set_main_window, set_notice, set_proxy,
    set_proxy_enabled, set_search_query, set_theme_mode, some_selected, switching_account_id,
    theme_mode, toggle_select, toggle_select_all, update_status,
};
