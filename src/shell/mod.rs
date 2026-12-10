//! The one screen: a header with version & about, the proxy/action toolbar,
//! and the virtualized, reorderable account cards.

mod account_card;
mod header;
mod proxy_bar;
#[cfg(test)]
mod tests;

use std::time::Duration;

use bento::shell::{
    autostart_tray_item, bind_close_handler, close_behavior_submenu, confirm_close_dialog,
    remember_window_placement, restore_and_focus_window, NoticeCenter,
};
use nsh_base::theme;
use nsh_core::element::desktop::{current_window, quit, set_tray, tray, MenuItem};
use nsh_core::prelude::*;
use nsh_core::time::unix_ms;

use account_card::{account_card, VirtualDragReorder};
use header::header;
use proxy_bar::proxy_bar;

use crate::dialogs::{confirm_delete_dialog, import_progress_dialog};
use crate::store;
use crate::ui::{checkbox, empty_state, icon_action, icons, IconKind};

#[component]
pub(crate) fn Screen() -> impl IntoElement {
    let add_dialog_open = signal(false);
    let about_dialog_open = signal(false);
    let launch_args_dialog_open = signal(false);
    let pending_delete: Signal<Option<Vec<u32>>> = signal(None);
    let close_prompt_open = signal(false);
    let saved = store::proxy();
    let host = signal(saved.host.clone());
    let port = signal(saved.port.to_string());
    // The clock the "3 分钟前" and reset labels read, so they age without a
    // refresh; one tick a minute is enough for minute-grained text.
    let clock = signal(unix_ms() as i64);
    set_interval(Duration::from_secs(60), move || clock.set(unix_ms() as i64));
    let notices = NoticeCenter::global();
    notices.install_auto_dismiss();

    let main_window = current_window();
    store::set_main_window(main_window.clone());
    remember_window_placement(main_window.clone(), 720.0, 560.0);
    bind_close_handler(main_window.clone(), store::close_behavior, move || {
        close_prompt_open.set(true);
    });
    {
        let tray_close_behavior = computed(store::close_behavior);
        let win_click = main_window.clone();
        let win_menu = main_window.clone();
        let win_about = main_window.clone();
        // Memoize `close_behavior` via `computed` so unrelated mutations on the
        // monolithic `State` signal (`busy`, `refreshing_ids`, `import_progress`,
        // `accounts`, selection) never re-run `set_tray` and invalidate Win32
        // tray menu IDs while `TrackPopupMenuEx` is open.
        effect(move || {
            let behavior = tray_close_behavior.get();
            let tooltip = format!("Wonton v{}", crate::APP_VERSION);
            let win_on_click = win_click.clone();
            let win_on_show = win_menu.clone();
            let win_on_about = win_about.clone();
            set_tray(
                tray()
                    .icon(icons::tray_icon_src())
                    .tooltip(tooltip)
                    .on_click(move |_| restore_and_focus_window(&win_on_click))
                    .menu([
                        MenuItem::new("显示主窗口")
                            .on_select(move || restore_and_focus_window(&win_on_show)),
                        MenuItem::new("刷新全部账号").on_select(store::refresh_all),
                        MenuItem::new("关于与检查更新…").on_select(move || {
                            restore_and_focus_window(&win_on_about);
                            about_dialog_open.set(true);
                        }),
                        MenuItem::separator(),
                        autostart_tray_item(),
                        close_behavior_submenu(behavior, store::set_close_behavior),
                        MenuItem::separator(),
                        MenuItem::new("退出 Wonton").on_select(quit),
                    ]),
            );
        });
    }
    cleanup(|| set_tray(None));

    let prompt_window = main_window.clone();
    view()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(header(about_dialog_open))
        .child(proxy_bar(
            host,
            port,
            add_dialog_open,
            launch_args_dialog_open,
            pending_delete,
        ))
        .child(accounts(clock, pending_delete))
        .child(notices.overlay(move || {
            !add_dialog_open.get()
                && !about_dialog_open.get()
                && !launch_args_dialog_open.get()
                && pending_delete.get().is_none()
                && !close_prompt_open.get()
        }))
        .child(when(add_dialog_open, move || {
            crate::add_dialog::add_dialog().on_close(move || add_dialog_open.set(false))
        }))
        .child(when(launch_args_dialog_open, move || {
            crate::launch_args_dialog::launch_args_dialog()
                .on_close(move || launch_args_dialog_open.set(false))
        }))
        .child(when(about_dialog_open, move || {
            bento::updater::about_dialog(
                crate::APP_META,
                store::update_status,
                store::check_for_updates_action,
                move || about_dialog_open.set(false),
            )
        }))
        .child(when(
            move || pending_delete.get().is_some(),
            move || confirm_delete_dialog(pending_delete),
        ))
        .child(when(close_prompt_open, move || {
            confirm_close_dialog(
                close_prompt_open,
                prompt_window.clone(),
                crate::APP_META.name,
                store::set_close_behavior,
            )
        }))
        .child(when(move || store::import_progress().is_some(), import_progress_dialog))
}

fn accounts(clock: Signal<i64>, pending_delete: Signal<Option<Vec<u32>>>) -> impl IntoElement {
    let drag = VirtualDragReorder::new(store::account_ids, store::reorder_account);

    view()
        .flex_1()
        .child(when(
            move || store::account_count() == 0,
            || {
                view().flex_1().child(empty_state(
                    "还没有账号",
                    "点击上方“+”添加账号，或使用导入图标读取 JSON 文件。",
                ))
            },
        ))
        .child(when(move || store::account_count() > 0, move || {
            let drag = drag.clone();
            view()
                .flex_1()
                .child(selection_bar())
                .child(
                    virtual_list(store::account_count, move |at| {
                        account_card(at, clock, drag.clone(), pending_delete)
                    })
                    .keys(store::account_ids)
                    .estimated_item_size(px(140.0))
                    .content_padding_x(px(16.0))
                    .content_padding_top(px(4.0))
                    .content_padding_bottom(px(12.0))
                    .row_gap(px(8.0))
                    .flex_1(),
                )
        }))
}

fn selection_bar() -> impl IntoElement {
    view()
        .h(px(34.0))
        .flex_row()
        .items_center()
        .gap_3()
        .px_4()
        .child(checkbox(
            store::all_selected,
            store::some_selected,
            "全选账号",
            Some("全选"),
            |_| store::toggle_select_all(),
        ))
        .child(
            text(move || {
                let selected = store::selected_count();
                let total = store::account_count();
                if selected > 0 {
                    format!("已选 {selected}/{total} 个（导出 / 刷新 / 删除仅含所选）")
                } else if total >= 2 {
                    format!("共 {total} 个 · 拖拽排序")
                } else {
                    format!("共 {total} 个")
                }
            })
            .text_xs()
            .tabular_nums()
            .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(when(move || store::selected_count() > 0, || {
            icon_action(IconKind::Subtle, icons::CLOSE, "取消选择", store::clear_selection)
        }))
}
