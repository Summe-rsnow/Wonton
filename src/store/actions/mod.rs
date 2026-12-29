//! What the buttons do: the network and launcher work behind adding,
//! refreshing, switching, importing, and checking for updates. Every flow
//! reports through the notice line or dedicated status signals and keeps the
//! account list usable while it runs.

mod launch;
mod oauth;
mod transfer;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use bento::shell::WindowProgressState;
use nsh_core::prelude::*;

use super::quota::refresh_account;
use super::state::{
    Tone, account_by_id, account_count, account_ids, busy, clear_taskbar_progress,
    commit_proxy_draft_if_dirty, is_account_refreshing, proxy, selected_account_ids,
    set_account_refreshing, set_busy, set_notice, set_taskbar_progress, set_update_status,
    switching_account_id, update_checking,
};
use crate::launch as app_launch;

pub(crate) use launch::{launch_account_target, launch_target_app, test_proxy_action};
#[cfg(test)]
pub(super) use oauth::{
    OAuthCallbackAction, OAuthReadStatus, evaluate_oauth_callback_line, read_http_request_line,
    read_http_request_line_bounded,
};
pub(crate) use oauth::{add_account_by_oauth, cancel_oauth, oauth_waiting};
pub(crate) use transfer::{
    add_tokens, export_accounts_action, import_accounts_action, import_local,
};

fn resolve_proxy_or_notify() -> Option<app_launch::ProxyConfig> {
    match commit_proxy_draft_if_dirty() {
        Ok(config) => Some(config),
        Err(error) => {
            set_notice(error, Tone::Bad);
            None
        }
    }
}

/// Runs `items` through up to `max_concurrency` staggered async workers,
/// invoking `on_progress` after each item and `on_done` once the last finishes.
fn run_concurrent_queue<T, R>(
    items: Vec<T>,
    max_concurrency: usize,
    worker_fn: impl Fn(T) -> std::pin::Pin<Box<dyn std::future::Future<Output = R>>> + 'static,
    on_progress: impl Fn(usize, usize, Option<&T>, Option<&R>) + 'static,
    on_done: impl Fn(Vec<R>) + 'static,
) where
    T: 'static,
    R: 'static,
{
    let total = items.len();
    let worker_count = total.min(max_concurrency).max(1);
    struct QueueState<T, R> {
        queue: VecDeque<T>,
        results: Vec<R>,
        completed: usize,
        remaining_workers: usize,
    }

    let state = Rc::new(RefCell::new(QueueState {
        queue: VecDeque::from(items),
        results: Vec::with_capacity(total),
        completed: 0,
        remaining_workers: worker_count,
    }));
    let worker_fn = Rc::new(worker_fn);
    let on_progress = Rc::new(on_progress);
    let on_done = Rc::new(on_done);

    {
        let st = state.borrow();
        on_progress(0, total, st.queue.front(), None);
    }

    for worker_index in 0..worker_count {
        let state = Rc::clone(&state);
        let worker_fn = Rc::clone(&worker_fn);
        let on_progress = Rc::clone(&on_progress);
        let on_done = Rc::clone(&on_done);
        spawn(async move {
            if worker_index > 0 {
                timer(Duration::from_millis(worker_index as u64 * 40)).await;
            }
            loop {
                let next_item = {
                    let mut st = state.borrow_mut();
                    let item = st.queue.pop_front();
                    if let Some(ref current) = item {
                        on_progress(st.completed, total, Some(current), None);
                    }
                    item
                };
                let Some(item) = next_item else {
                    break;
                };

                let result = worker_fn(item).await;

                let mut st = state.borrow_mut();
                st.completed += 1;
                on_progress(st.completed, total, None, Some(&result));
                st.results.push(result);
            }

            let finished_results = {
                let mut st = state.borrow_mut();
                st.remaining_workers -= 1;
                (st.remaining_workers == 0).then(|| std::mem::take(&mut st.results))
            };
            if let Some(results) = finished_results {
                on_done(results);
            }
        });
    }
}

fn update_batch_taskbar_progress(completed: usize, total: usize) {
    if total == 0 {
        clear_taskbar_progress();
    } else if completed == 0 {
        set_taskbar_progress(WindowProgressState::Indeterminate, None);
    } else {
        set_taskbar_progress(
            WindowProgressState::Normal,
            Some(completed as f32 / total as f32),
        );
    }
}

/// Refreshes selected accounts when any are checked, otherwise refreshes all accounts.
pub(crate) fn refresh_selected_or_all() {
    if busy() || switching_account_id().is_some() {
        return;
    }
    if account_count() == 0 {
        set_notice("还没有账号", Tone::Info);
        return;
    }
    if resolve_proxy_or_notify().is_none() {
        return;
    }
    let selected = selected_account_ids();
    if selected.is_empty() {
        refresh_ids(account_ids(), false);
    } else {
        refresh_ids(selected, true);
    }
}

/// Refreshes every account's quota concurrently (up to 5 workers), reporting one notice at the end.
pub(crate) fn refresh_all() {
    if busy() || switching_account_id().is_some() {
        return;
    }
    if account_count() == 0 {
        set_notice("还没有账号", Tone::Info);
        return;
    }
    if resolve_proxy_or_notify().is_none() {
        return;
    }
    refresh_ids(account_ids(), false);
}

fn refresh_ids(ids: Vec<u32>, is_selection: bool) {
    let ids: Vec<u32> = ids
        .into_iter()
        .filter(|&id| !is_account_refreshing(id))
        .collect();
    if ids.is_empty() {
        return;
    }
    let count = ids.len();
    for &id in &ids {
        set_account_refreshing(id, true);
    }
    set_busy(true);
    run_concurrent_queue(
        ids,
        5,
        |id| {
            Box::pin(async move {
                refresh_account(id).await;
                account_by_id(id).is_some_and(|account| account.error.is_some())
            })
        },
        |completed, total, _, _| {
            update_batch_taskbar_progress(completed, total);
        },
        move |failures| {
            clear_taskbar_progress();
            set_busy(false);
            let failed = failures.into_iter().filter(|failed| *failed).count();
            if failed == 0 {
                if is_selection {
                    set_notice(format!("已刷新 {count} 个选中账号"), Tone::Ok);
                } else {
                    set_notice("额度已刷新", Tone::Ok);
                }
            } else {
                set_notice(format!("{failed} 个账号刷新失败"), Tone::Bad);
            }
        },
    );
}

/// Refreshes one account now, from its own row.
pub(crate) fn refresh_account_now(id: u32) {
    if is_account_refreshing(id) || switching_account_id() == Some(id) {
        return;
    }
    if resolve_proxy_or_notify().is_none() {
        return;
    }
    set_account_refreshing(id, true);
    spawn(async move {
        refresh_account(id).await;
    });
}

/// Checks GitHub Releases for a newer version of Wonton.
pub(crate) fn check_for_updates_action() {
    let proxy_cfg = proxy();
    let proxy_url = proxy_cfg.enabled.then(|| proxy_cfg.url());
    bento::updater::run_update_check(
        crate::APP_META,
        proxy_url,
        update_checking,
        set_update_status,
    );
}
