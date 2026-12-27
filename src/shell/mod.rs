//! The one screen: a header with version & about/settings, the proxy/action toolbar,
//! and the virtualized, reorderable account cards.

mod account_card;
mod header;
mod proxy_bar;
#[cfg(test)]
mod tests;

use std::time::Duration;

use bento::keymap::{actions as keymap_actions, bind_desktop_keymap};
use bento::shell::{
    NoticeCenter, autostart_tray_item, bind_aux_navigation, bind_close_handler,
    close_behavior_submenu, confirm_close_dialog, remember_window_placement,
    restore_and_focus_window, toggle_window_fullscreen,
};
use nsh_core::element::desktop::{MenuItem, Tray, WindowRef, current_window, quit, set_tray, tray};
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use nsh_core::time::unix_ms;

use account_card::{VirtualDragReorder, account_card};
use header::header;
use proxy_bar::proxy_bar;

use crate::dialogs::{confirm_delete_dialog, import_progress_dialog};
use crate::store;
use crate::ui::{
    BorderRole, IconKind, SurfaceRole, TextRole, border_color, checkbox, empty_state_with_action,
    icon_action, icons, search_field_with_ref, surface_color, text_color_role,
};

#[component]
pub(crate) fn Screen() -> impl IntoElement {
    let add_dialog_open = signal(false);
    let about_dialog_open = signal(false);
    let launch_args_dialog_open = signal(false);
    let settings_dialog_open = signal(false);
    let pending_delete: Signal<Option<Vec<u32>>> = signal(None);
    let close_prompt_open = signal(false);
    let saved = store::proxy();
    let host = signal(saved.host.clone());
    let port = signal(saved.port.to_string());
    let host_input_ref = element_ref();
    let search_input_ref = element_ref();
    // The clock the "3 分钟前" and reset labels read, so they age without a
    // refresh; one tick a minute is enough for minute-grained text.
    let clock = signal(unix_ms() as i64);
    let clock_task = set_interval(Duration::from_secs(60), move || clock.set(unix_ms() as i64));
    cleanup(move || clock_task.cancel());
    let notices = NoticeCenter::global();
    notices.install_auto_dismiss();

    let drag = VirtualDragReorder::new(store::account_ids, store::reorder_account);

    let main_window = current_window();
    store::set_main_window(main_window.clone());
    remember_window_placement(main_window.clone(), 720.0, 560.0);
    bind_close_handler(main_window.clone(), store::close_behavior, move || {
        close_prompt_open.set(true);
    });
    {
        fn build_wonton_tray(win: WindowRef, about_dialog_open: Signal<bool>) -> Tray {
            let behavior = untracked(store::close_behavior);
            let tooltip = format!("Wonton v{}", crate::APP_VERSION);
            let win_on_click = win.clone();
            let win_on_show = win.clone();
            let win_on_about = win.clone();
            let win_on_open = win;
            tray()
                .icon(icons::tray_icon_src())
                .tooltip(tooltip)
                .on_click(move |_| restore_and_focus_window(&win_on_click))
                .on_menu_open(move || {
                    set_tray(build_wonton_tray(win_on_open.clone(), about_dialog_open));
                })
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
                ])
        }

        // Refresh tray menu dynamically on `on_menu_open` so state changes never
        // rebuild the menu or invalidate Win32 menu IDs while `TrackPopupMenuEx` is open.
        set_tray(build_wonton_tray(main_window.clone(), about_dialog_open));
    }
    cleanup(|| set_tray(None));

    let any_dialog_open = move || {
        add_dialog_open.get()
            || about_dialog_open.get()
            || launch_args_dialog_open.get()
            || settings_dialog_open.get()
            || pending_delete.get().is_some()
            || close_prompt_open.get()
            || store::import_progress().is_some()
    };

    // Desktop Keymap (`app.settings` Ctrl+,, `search.focus` Ctrl+F, `app.refresh` Ctrl+R,
    // `navigation.back` Alt+Left, `window.fullscreen` Alt+Enter — NO `F11`).
    // Honors `When::Auto` IME composition protection, recording isolation, and modal isolation.
    let win_keymap = main_window.clone();
    let search_ref_keymap = search_input_ref;
    let host_ref_keymap = host_input_ref;
    bind_desktop_keymap(
        store::desktop_keymap(),
        || vec!["main".to_owned()],
        any_dialog_open,
        move |action_id| match action_id {
            keymap_actions::APP_SETTINGS => {
                store::clear_notice();
                settings_dialog_open.set(true);
            }
            keymap_actions::SEARCH_FOCUS => {
                if store::account_count() > 0 {
                    search_ref_keymap.focus();
                    let len = store::search_query_untracked().encode_utf16().count() as u32;
                    search_ref_keymap.set_selection(0, len);
                } else {
                    host_ref_keymap.focus();
                    let len = host.get_untracked().encode_utf16().count() as u32;
                    host_ref_keymap.set_selection(0, len);
                }
            }
            keymap_actions::APP_REFRESH => {
                store::refresh_selected_or_all();
            }
            keymap_actions::NAVIGATION_BACK => {
                if !store::search_query_untracked().is_empty() {
                    store::clear_search_query();
                } else if store::selected_count() > 0 {
                    store::clear_selection();
                }
            }
            keymap_actions::WINDOW_FULLSCREEN => {
                toggle_window_fullscreen(&win_keymap);
            }
            _ => {}
        },
    );

    let drag_escape = drag.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            ..Default::default()
        },
        move |_| {
            if store::is_keymap_recording() {
                store::set_keymap_recording(false);
            } else if drag_escape.cancel_active() {
                // Active card drag canceled cleanly back to original slot
            } else if close_prompt_open.get_untracked() {
                close_prompt_open.set(false);
            } else if pending_delete.get_untracked().is_some() {
                pending_delete.set(None);
            } else if settings_dialog_open.get_untracked() {
                settings_dialog_open.set(false);
            } else if launch_args_dialog_open.get_untracked() {
                launch_args_dialog_open.set(false);
            } else if add_dialog_open.get_untracked() {
                add_dialog_open.set(false);
            } else if about_dialog_open.get_untracked() {
                about_dialog_open.set(false);
            } else if !store::search_query_untracked().is_empty() {
                store::clear_search_query();
            } else if store::selected_count() > 0 {
                store::clear_selection();
            }
        },
    );

    let prompt_window = main_window.clone();
    bind_aux_navigation(
        view()
            .flex_1()
            .bg(move || surface_color(SurfaceRole::Base))
            .text_color(move || text_color_role(TextRole::Primary))
            .child(header(about_dialog_open, settings_dialog_open))
            .child(proxy_bar(
                host,
                port,
                host_input_ref,
                add_dialog_open,
                launch_args_dialog_open,
                pending_delete,
            ))
            .child(accounts(
                clock,
                drag,
                search_input_ref,
                add_dialog_open,
                pending_delete,
                any_dialog_open,
            ))
            .child(notices.overlay(move || !any_dialog_open()))
            .child(when(add_dialog_open, move || {
                crate::add_dialog::add_dialog().on_close(move || add_dialog_open.set(false))
            }))
            .child(when(launch_args_dialog_open, move || {
                crate::launch_args_dialog::launch_args_dialog()
                    .on_close(move || launch_args_dialog_open.set(false))
            }))
            .child(when(settings_dialog_open, move || {
                crate::settings_dialog::settings_dialog()
                    .on_close(move || settings_dialog_open.set(false))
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
            .child(when(
                move || store::import_progress().is_some(),
                import_progress_dialog,
            )),
        || {
            if !store::search_query_untracked().is_empty() {
                store::clear_search_query();
            } else if store::selected_count() > 0 {
                store::clear_selection();
            }
        },
        || {},
    )
}

fn accounts(
    clock: Signal<i64>,
    drag: VirtualDragReorder,
    search_input_ref: ElementRef,
    add_dialog_open: Signal<bool>,
    pending_delete: Signal<Option<Vec<u32>>>,
    any_dialog_open: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let drag_up = drag.clone();
    let drag_down = drag.clone();
    let key_opts = KeyOptions {
        scope: KeyScope::Window,
        when: When::Auto,
        ..Default::default()
    };
    on_key_with("up", key_opts, move |_| {
        if !untracked(any_dialog_open)
            && !store::is_keymap_recording()
            && let Some(focused_id) = drag_up.focused_id.get_untracked()
            && store::search_query_untracked().trim().is_empty()
            && untracked(store::account_count) >= 2
        {
            let _ = drag_up.move_by_step(focused_id, -1);
        }
    });
    on_key_with("down", key_opts, move |_| {
        if !untracked(any_dialog_open)
            && !store::is_keymap_recording()
            && let Some(focused_id) = drag_down.focused_id.get_untracked()
            && store::search_query_untracked().trim().is_empty()
            && untracked(store::account_count) >= 2
        {
            let _ = drag_down.move_by_step(focused_id, 1);
        }
    });

    view()
        .flex_1()
        .child(when(
            move || store::account_count() == 0,
            move || {
                view().flex_1().child(empty_state_with_action(
                    icons::LAYERS,
                    "还没有账号",
                    "点击上方“+”添加账号，或使用导入图标读取 JSON 文件。",
                    Some(("立即添加账号…", move || {
                        store::clear_notice();
                        add_dialog_open.set(true);
                    })),
                ))
            },
        ))
        .child(when(
            move || store::account_count() > 0,
            move || {
                let drag = drag.clone();
                view()
                    .flex_1()
                    .child(selection_bar(search_input_ref))
                    .child(when(
                        move || store::filtered_account_count() == 0,
                        || {
                            view().flex_1().child(empty_state_with_action(
                                icons::SEARCH,
                                "没有匹配的账号",
                                "当前筛选条件下未找到匹配邮箱，可修改关键词或清除筛选。",
                                Some(("清除筛选", store::clear_search_query)),
                            ))
                        },
                    ))
                    .child(when(
                        move || store::filtered_account_count() > 0,
                        move || {
                            let drag = drag.clone();
                            list(store::filtered_account_count, move |at| {
                                account_card(at, clock, drag.clone(), pending_delete)
                            })
                            .keys(store::filtered_account_ids)
                            .estimated_item_size(px(140.0))
                            .content_padding_x(px(16.0))
                            .content_padding_top(px(8.0))
                            .content_padding_bottom(px(12.0))
                            .row_gap(px(8.0))
                            .flex_1()
                        },
                    ))
            },
        ))
}

fn selection_bar(search_input_ref: ElementRef) -> impl IntoElement {
    view()
        .min_h(px(40.0))
        .py_1()
        .flex_row()
        .items_center()
        .gap_3()
        .px_4()
        .border_b_1()
        .border_color(move || border_color(BorderRole::Subtle))
        .bg(move || surface_color(SurfaceRole::Inset))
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
                let shown = store::filtered_account_count();
                if selected > 0 {
                    format!("已选 {selected}/{total} 个（导出 / 刷新 / 删除仅含所选）")
                } else if !store::search_query().trim().is_empty() {
                    format!("匹配 {shown}/{total} 个")
                } else if total >= 2 {
                    format!("共 {total} 个 · 拖拽排序")
                } else {
                    format!("共 {total} 个")
                }
            })
            .text_xs()
            .tabular_nums()
            .text_color(move || text_color_role(TextRole::Secondary)),
        )
        .child(view().flex_1())
        .child(view().w(px(196.0)).child(search_field_with_ref(
            store::search_query,
            "筛选账号邮箱…".to_owned(),
            "筛选账号",
            search_input_ref,
            store::set_search_query,
            store::clear_search_query,
        )))
        .child(when(
            move || store::selected_count() > 0,
            || {
                icon_action(
                    IconKind::Subtle,
                    icons::CLOSE,
                    "取消选择",
                    store::clear_selection,
                )
            },
        ))
}
