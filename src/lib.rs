//! Wonton: Antigravity accounts and their quotas on one screen, and the proxy
//! the client starts behind. `nsh.json` `"root"` names [`App`].

mod add_dialog;
mod dialogs;
mod format;
mod google;
mod launch;
mod launch_args_dialog;
mod localdb;
mod settings_dialog;
mod shell;
mod store;
mod ui;

use bento::AppMeta;
use nsh_base::theme;
use nsh_core::prelude::*;

pub(crate) const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) const APP_META: AppMeta = AppMeta {
    name: "Wonton",
    version: APP_VERSION,
    tagline: "轻量、原生的 Antigravity 多账号与额度管理工具",
    github_repo: "Summe-rsnow/Wonton",
    license: "Apache-2.0",
    brand_mark: |size| ui::icons::brand_mark(size).into_element(),
};

/// The app's UI set (`nsh.json` `"rust"`).
#[native_module("wonton/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

fn app_root(
    test_autostart: Option<bool>,
    test_silent: Option<bool>,
    enable_test_hooks: bool,
) -> impl IntoElement {
    if let Some(silent) = test_silent {
        bento::shell::set_silent_launch_for_test(silent);
    }
    match test_autostart {
        Some(initial) => {
            store::load_without_os_autostart();
            bento::shell::init_autostart_for_test(initial);
        }
        None => store::load(),
    }
    bento::shell::desktop_window(APP_META.name, 720.0, 560.0, 48.0, move || {
        if enable_test_hooks {
            let opts = KeyOptions {
                scope: KeyScope::Window,
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            };
            on_key_with("ctrl+alt+1", opts.clone(), |_| {
                store::apply_quota_update_for_test(
                    "alpha@wonton.test",
                    0.08,
                    Some(0.42),
                    None,
                    None,
                );
                store::apply_quota_update_for_test(
                    "beta@wonton.test",
                    0.63,
                    Some(0.81),
                    None,
                    None,
                );
            });
            on_key_with("ctrl+alt+2", opts.clone(), |_| {
                store::apply_quota_update_for_test(
                    "gamma@wonton.test",
                    0.5,
                    Some(0.5),
                    None,
                    Some("网络超时"),
                );
            });
            on_key_with("ctrl+alt+3", opts, |_| {
                let next = !bento::motion::simulated_reduce_motion();
                bento::motion::set_simulated_reduce_motion(next);
            });
        }
        view()
            .flex_1()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            .p_safe_area()
            .child(shell::screen())
    })
}

/// The app's root: the whole surface, on the theme's background. The saved
/// accounts are read once, before the screen is built.
#[component]
pub fn App() -> impl IntoElement {
    app_root(None, None, false)
}

#[doc(hidden)]
#[component]
pub fn TestApp() -> impl IntoElement {
    app_root(Some(false), Some(false), false)
}

#[doc(hidden)]
#[component]
pub fn SilentTestApp() -> impl IntoElement {
    app_root(Some(false), Some(true), false)
}

#[doc(hidden)]
#[component]
pub fn M4HarnessApp() -> impl IntoElement {
    app_root(Some(false), Some(false), true)
}

#[doc(hidden)]
pub fn seed_storage_entry_with_last_used_for_test(
    accounts: &[(&str, &str)],
    last_used_email: Option<&str>,
) -> (String, String) {
    store::seed_headless_storage_entry_for_test(accounts, last_used_email)
}

#[doc(hidden)]
pub fn seed_storage_entry_with_proxy_for_test(
    accounts: &[(&str, &str)],
    proxy_enabled: bool,
    proxy_host: &str,
    proxy_port: u16,
    last_used_email: Option<&str>,
) -> (String, String) {
    store::seed_headless_storage_entry_with_proxy_for_test(
        accounts,
        proxy_enabled,
        proxy_host,
        proxy_port,
        last_used_email,
    )
}

#[doc(hidden)]
pub fn simulate_quota_update_for_test(
    email: &str,
    remaining: f32,
    weekly_remaining: Option<f32>,
    reset: Option<&str>,
    error: Option<&str>,
) {
    store::apply_quota_update_for_test(email, remaining, weekly_remaining, reset, error);
}

#[doc(hidden)]
pub fn account_emails_for_test() -> Vec<String> {
    store::account_ids()
        .into_iter()
        .filter_map(|id| store::account_by_id(id).map(|a| a.email))
        .collect()
}
