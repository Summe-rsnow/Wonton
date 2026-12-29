//! Token paste, local DB import, and JSON batch import/export account flows.

use std::cell::RefCell;
use std::io::Read;
use std::rc::Rc;

use nsh_core::file_dialog::FileFilter;
use nsh_core::prelude::*;
use nsh_core::time::unix_ms;

use super::super::quota::{refresh_account_if_idle, set_token};
use super::super::state::{
    ImportProgress, Tone, busy, clear_selection, clear_taskbar_progress, export_items,
    insert_account, set_busy, set_import_progress, set_notice,
};
use super::{resolve_proxy_or_notify, run_concurrent_queue, update_batch_taskbar_progress};
use crate::google::{self, ImportEntry};
use crate::launch;

/// Adds every refresh token in `text`. Failures are counted, not fatal: one bad
/// token does not stop the rest.
pub(crate) fn add_tokens(text: String) {
    if busy() {
        set_notice("当前有其他操作正在进行，请稍候", Tone::Info);
        return;
    }
    let tokens = google::parse_tokens(&text);
    if tokens.is_empty() {
        set_notice("没有识别到 refresh_token", Tone::Bad);
        return;
    }
    let Some(proxy) = resolve_proxy_or_notify() else {
        return;
    };
    let total = tokens.len();
    set_busy(true);
    update_batch_taskbar_progress(0, total);
    spawn(async move {
        let mut added = 0;
        let mut failed = Vec::new();
        for (idx, token) in tokens.into_iter().enumerate() {
            match google::refresh(&token, proxy.clone()).await {
                Ok(tokens) => match google::email(&tokens.access_token, proxy.clone()).await {
                    Ok(email) => {
                        let id = insert_account(&email, &token);
                        set_token(id, tokens);
                        refresh_account_if_idle(id).await;
                        added += 1;
                    }
                    Err(error) => failed.push(error),
                },
                Err(error) => failed.push(error),
            }
            update_batch_taskbar_progress(idx + 1, total);
        }
        clear_taskbar_progress();
        set_busy(false);
        if failed.is_empty() {
            set_notice(format!("已添加 {added} 个账号"), Tone::Ok);
        } else {
            set_notice(
                format!("已添加 {added} 个，{} 个失败：{}", failed.len(), failed[0]),
                Tone::Bad,
            );
        }
    });
}

/// Imports the account already signed in on this machine, from the app's
/// own database.
pub(crate) fn import_local() {
    if busy() {
        set_notice("当前有其他操作正在进行，请稍候", Tone::Info);
        return;
    }
    let Some(proxy) = resolve_proxy_or_notify() else {
        return;
    };
    set_busy(true);
    set_notice("正在读取本机数据库…", Tone::Info);
    spawn(async move {
        let read = match blocking(crate::localdb::read_local_token).await {
            Ok(result) => result,
            Err(error) => Err(error.to_string()),
        };
        let token = match read {
            Ok(token) => token,
            Err(error) => {
                set_busy(false);
                set_notice(format!("导入失败：{error}"), Tone::Bad);
                return;
            }
        };
        match google::refresh_with_rate_retry(&token, proxy.clone()).await {
            Ok(tokens) => match google::email(&tokens.access_token, proxy).await {
                Ok(email) => {
                    let id = insert_account(&email, &token);
                    set_token(id, tokens);
                    set_busy(false);
                    set_notice(format!("已导入 {email}"), Tone::Ok);
                    refresh_account_if_idle(id).await;
                }
                Err(error) => {
                    set_busy(false);
                    set_notice(format!("导入失败：{error}"), Tone::Bad);
                }
            },
            Err(error) => {
                set_busy(false);
                set_notice(format!("导入失败：{error}"), Tone::Bad);
            }
        }
    });
}

/// Exports either a single account, selected accounts, or all accounts as JSON.
pub(crate) fn export_accounts_action(single_id: Option<u32>) {
    let items = export_items(single_id);
    if items.is_empty() {
        set_notice("没有可导出的账号", Tone::Info);
        return;
    }
    let json = match google::format_export_json(&items) {
        Ok(json) => json,
        Err(error) => {
            set_notice(error, Tone::Bad);
            return;
        }
    };
    let count = items.len();
    let default_name = crate::format::default_export_filename(unix_ms() as i64);
    spawn(async move {
        let dialog = file_dialog()
            .file_name(&default_name)
            .filter(FileFilter::new("JSON", ["json"]))
            .title("导出账号");
        let path = match dialog.save_file().await {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                set_notice(format!("打开保存对话框失败：{error}"), Tone::Bad);
                return;
            }
        };
        let write_path = path.clone();
        let written = blocking(move || std::fs::write(&write_path, json))
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result.map_err(|error| format!("写入文件失败：{error}")));
        match written {
            Ok(()) => {
                if single_id.is_none() {
                    clear_selection();
                }
                set_notice(
                    format!("已导出 {count} 个账号至 {}", path.display()),
                    Tone::Ok,
                );
            }
            Err(error) => set_notice(error, Tone::Bad),
        }
    });
}

/// Imports an Antigravity-Manager JSON account export via a file open dialog,
/// refreshing tokens concurrently.
pub(crate) fn import_accounts_action() {
    if busy() {
        return;
    }
    let Some(proxy_cfg) = resolve_proxy_or_notify() else {
        return;
    };
    set_busy(true);
    spawn(async move {
        let dialog = file_dialog()
            .filter(FileFilter::new("JSON", ["json"]))
            .title("导入账号");
        let path = match dialog.open_file().await {
            Ok(path) => path,
            Err(error) => {
                set_busy(false);
                set_notice(format!("打开文件选择器失败：{error}"), Tone::Bad);
                return;
            }
        };
        let Some(path) = path else {
            set_busy(false);
            return;
        };

        const MAX_IMPORT_FILE_BYTES: u64 = 10 * 1024 * 1024;
        let read_path = path.clone();
        let contents = blocking(move || -> Result<String, String> {
            let file = std::fs::File::open(&read_path)
                .map_err(|error| format!("读取文件失败：{error}"))?;
            let mut bytes = Vec::new();
            file.take(MAX_IMPORT_FILE_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("读取文件失败：{error}"))?;
            if bytes.len() as u64 > MAX_IMPORT_FILE_BYTES {
                return Err("导入文件过大（上限 10 MB）".to_owned());
            }
            String::from_utf8(bytes).map_err(|_| "导入文件不是有效的 UTF-8 文本".to_owned())
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result);
        let raw = match contents {
            Ok(raw) => raw,
            Err(error) => {
                set_busy(false);
                set_notice(error, Tone::Bad);
                return;
            }
        };

        let entries = match google::parse_import_entries(&raw) {
            Ok(entries) => entries,
            Err(error) => {
                set_busy(false);
                set_notice(error, Tone::Bad);
                return;
            }
        };

        run_batch_import(entries, proxy_cfg);
    });
}

fn run_batch_import(entries: Vec<ImportEntry>, proxy_cfg: launch::ProxyConfig) {
    let success_count = Rc::new(RefCell::new(0_usize));
    let success_prog = Rc::clone(&success_count);
    let success_done = Rc::clone(&success_count);

    run_concurrent_queue(
        entries,
        6,
        move |entry| {
            let proxy_cfg = proxy_cfg.clone();
            Box::pin(async move { import_one_entry(entry, proxy_cfg).await })
        },
        move |completed, total, starting, finished| {
            if let Some(res) = finished
                && res.is_ok()
            {
                *success_prog.borrow_mut() += 1;
            }
            let success = *success_prog.borrow();
            let current_email = if let Some(entry) = starting {
                entry
                    .email
                    .clone()
                    .unwrap_or_else(|| "正在验证 refresh_token…".to_owned())
            } else if let Some(res) = finished {
                match res {
                    Ok(email) => email.clone(),
                    Err(_) => "导入失败".to_owned(),
                }
            } else {
                "准备导入…".to_owned()
            };
            update_batch_taskbar_progress(completed, total);
            set_import_progress(Some(ImportProgress {
                current: completed,
                total,
                success,
                failed: completed.saturating_sub(success),
                current_email,
            }));
        },
        move |results| {
            let total = results.len();
            let success = *success_done.borrow();
            let failed = total.saturating_sub(success);
            let first_error = results
                .into_iter()
                .find_map(|res| res.err())
                .unwrap_or_default();

            clear_taskbar_progress();
            set_import_progress(None);
            set_busy(false);
            if failed == 0 {
                set_notice(format!("已导入 {success} 个账号"), Tone::Ok);
            } else if success > 0 {
                set_notice(
                    format!("导入完成：{success} 个成功，{failed} 个失败：{first_error}"),
                    Tone::Bad,
                );
            } else {
                set_notice(format!("导入失败：{first_error}"), Tone::Bad);
            }
        },
    );
}

async fn import_one_entry(
    entry: ImportEntry,
    proxy_cfg: launch::ProxyConfig,
) -> Result<String, String> {
    let tokens = google::refresh_with_rate_retry(&entry.refresh_token, proxy_cfg.clone()).await?;
    let email = google::email(&tokens.access_token, proxy_cfg).await?;
    let id = insert_account(&email, &entry.refresh_token);
    set_token(id, tokens);
    refresh_account_if_idle(id).await;
    Ok(email)
}
