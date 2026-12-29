//! Proxy connectivity tests and Antigravity app launch / account-switch actions.

use nsh_core::prelude::*;
use nsh_core::time::unix_ms;

use super::super::quota::access_token;
use super::super::state::{
    Tone, account_by_id, clear_notice, is_account_refreshing, launch_args, mark_last_used_account,
    proxy_testing, set_account_refreshing, set_notice, set_proxy_testing, set_switching_account_id,
    switching_account_id,
};
use super::resolve_proxy_or_notify;
use crate::google;
use crate::launch;

#[derive(Default, Clone, Copy)]
struct TargetLaunchingState(bool);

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
                    proxy_cfg.display_url()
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
        let Some(refreshed) = account_by_id(id) else {
            set_account_refreshing(id, false);
            set_switching_account_id(None);
            set_notice("该账号已被删除，已取消切换", Tone::Info);
            return;
        };
        let expires_at_ms = Some(refreshed.expires_at)
            .filter(|&exp| exp > 0)
            .unwrap_or_else(|| unix_ms() as i64 + 3_600_000);
        let creds = launch::SwitchCredentials {
            email: refreshed.email.clone(),
            access_token: access,
            refresh_token: refreshed.refresh_token.clone(),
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
                if account_by_id(id).is_some() {
                    mark_last_used_account(&refreshed.email);
                }
                let route = if proxy_cfg.enabled {
                    format!("代理 {}", proxy_cfg.display_url())
                } else {
                    "直连".to_owned()
                };
                set_notice(
                    format!(
                        "已切换 {} 并启动 {}（pid {pid}），{route}",
                        refreshed.email,
                        target.label()
                    ),
                    Tone::Ok,
                );
            }
            Ok(launch::LaunchOutcome::CredentialsOnly) => {
                if account_by_id(id).is_some() {
                    mark_last_used_account(&refreshed.email);
                }
                set_notice(
                    format!(
                        "已写入 {} 的 {} 凭据（未检测到 agy.exe，可在终端运行 agy）",
                        refreshed.email,
                        target.label()
                    ),
                    Tone::Ok,
                );
            }
            Err(error) => set_notice(error, Tone::Bad),
        }
    });
}
