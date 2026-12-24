//! Compact HTTP proxy configuration and global account/client action toolbar.

use bento::motion::{MotionToken, effective_duration_for};
use nsh_core::prelude::*;

use crate::launch::{LaunchTarget, ProxyConfig};
use crate::store::{self, Tone};
use crate::ui::{
    BorderRole, IconKind, SurfaceRole, TextRole, ValueTone, border_color, icon_action,
    icon_action_spinning_with_tip, icon_action_with_tip, icons, status_badge, surface_color,
    text_color_role, text_field, toggle_switch, toolbar_separator,
};

pub(super) fn proxy_bar(
    host: Signal<String>,
    port: Signal<String>,
    host_input_ref: ElementRef,
    add_dialog_open: Signal<bool>,
    launch_args_dialog_open: Signal<bool>,
    pending_delete: Signal<Option<Vec<u32>>>,
) -> impl IntoElement {
    let build_config = move || ProxyConfig {
        enabled: store::proxy().enabled,
        protocol: "http".to_owned(),
        host: host.get_untracked().trim().to_owned(),
        port: port.get_untracked().trim().parse::<u16>().unwrap_or(0),
    };
    let save = move || {
        let config = build_config();
        match config.validate() {
            Ok(()) => {
                if store::set_proxy(config) {
                    store::set_notice("代理已保存", Tone::Ok);
                }
            }
            Err(error) => store::set_notice(error, Tone::Bad),
        }
    };
    let test_proxy = move || store::test_proxy_action(build_config());

    view()
        .flex_row()
        .items_center()
        .gap_2()
        .flex_wrap()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(move || border_color(BorderRole::Subtle))
        .bg(move || surface_color(SurfaceRole::Base))
        .child(toggle_switch(
            move || store::proxy().enabled,
            "启用 HTTP 代理",
            Some("HTTP 代理"),
            store::set_proxy_enabled,
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .opacity(move || {
                    if store::proxy().enabled {
                        1.0_f32
                    } else {
                        0.45_f32
                    }
                })
                .transition_opacity()
                .duration(move || effective_duration_for(MotionToken::Hover))
                .child(
                    text_field(host, "127.0.0.1", move |text: &str| {
                        host.set(text.to_owned());
                        store::set_proxy_draft_fields(text, &port.get_untracked());
                    })
                    .on_submit(move |_: &str| save())
                    .element_ref(&host_input_ref)
                    .select_text_on_focus(true)
                    .auto_correct(false)
                    .label("主机地址")
                    .w(px(136.0)),
                )
                .child(
                    text(":")
                        .text_xs()
                        .text_color(move || text_color_role(TextRole::Secondary)),
                )
                .child(
                    text_field(port, "7890", move |text: &str| {
                        port.set(text.to_owned());
                        store::set_proxy_draft_fields(&host.get_untracked(), text);
                    })
                    .on_submit(move |_: &str| save())
                    .select_text_on_focus(true)
                    .auto_correct(false)
                    .label("端口")
                    .w(px(64.0)),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(icon_action_with_tip(
                    IconKind::Secondary,
                    icons::ACTIVITY,
                    "测试",
                    move || {
                        if store::proxy_testing() {
                            "正在测试代理…"
                        } else {
                            "测试代理连通性"
                        }
                    },
                    store::proxy_testing,
                    test_proxy,
                ))
                .child(icon_action_with_tip(
                    IconKind::Secondary,
                    icons::SAVE,
                    "保存",
                    move || {
                        if store::proxy_is_dirty() {
                            "保存代理设置（有未保存修改）"
                        } else {
                            "保存代理设置"
                        }
                    },
                    || false,
                    save,
                ))
                .child(when(store::proxy_is_dirty, || {
                    status_badge("未保存", ValueTone::Warn)
                })),
        )
        .child(view().flex_1())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(icon_action_with_tip(
                    IconKind::Secondary,
                    icons::UPLOAD,
                    "导入",
                    move || {
                        if store::busy() {
                            "正在导入…"
                        } else {
                            "导入账号 JSON"
                        }
                    },
                    store::busy,
                    store::import_accounts_action,
                ))
                .child(icon_action_with_tip(
                    IconKind::Secondary,
                    icons::DOWNLOAD,
                    "导出",
                    move || {
                        let count = store::selected_count();
                        if count > 0 {
                            format!("导出已选 {count} 个账号")
                        } else {
                            "导出全部账号".to_owned()
                        }
                    },
                    || false,
                    move || store::export_accounts_action(None),
                ))
                .child(icon_action_spinning_with_tip(
                    IconKind::Secondary,
                    icons::REFRESH,
                    move || {
                        if store::selected_count() > 0 {
                            SharedString::from("刷新选中账号")
                        } else {
                            SharedString::from("全部刷新")
                        }
                    },
                    move || {
                        if store::is_any_refreshing() || store::busy() {
                            "正在刷新…".to_owned()
                        } else {
                            let count = store::selected_count();
                            if count > 0 {
                                format!("刷新已选 {count} 个账号")
                            } else {
                                "刷新全部账号".to_owned()
                            }
                        }
                    },
                    store::busy,
                    store::is_any_refreshing,
                    store::refresh_selected_or_all,
                ))
                .child(icon_action_with_tip(
                    IconKind::ToolbarDanger,
                    icons::TRASH,
                    "删除",
                    move || {
                        let count = store::selected_count();
                        if count > 0 {
                            format!("删除已选 {count} 个账号")
                        } else {
                            "删除已选账号（请先勾选）".to_owned()
                        }
                    },
                    move || store::selected_count() == 0 || store::busy(),
                    move || {
                        let ids = store::selected_account_ids();
                        if !ids.is_empty() {
                            pending_delete.set(Some(ids));
                        }
                    },
                ))
                .child(icon_action(
                    IconKind::Primary,
                    icons::PLUS,
                    "添加账号…",
                    move || {
                        store::clear_notice();
                        add_dialog_open.set(true);
                    },
                ))
                .child(toolbar_separator())
                .child(icon_action_with_tip(
                    IconKind::Secondary,
                    icons::SLIDERS,
                    "启动参数",
                    move || {
                        let active = store::launch_args().enabled_summary();
                        if active.is_empty() {
                            "配置启动参数（未启用）".to_owned()
                        } else {
                            format!("配置启动参数（已启用 {}）", active.join("、"))
                        }
                    },
                    || false,
                    move || {
                        store::clear_notice();
                        launch_args_dialog_open.set(true);
                    },
                ))
                .child(icon_action_with_tip(
                    IconKind::ToolbarLaunch,
                    icons::ROCKET,
                    "启动反重力",
                    "启动 Antigravity 经典版",
                    || false,
                    move || store::launch_target_app(LaunchTarget::Classic),
                ))
                .child(icon_action_with_tip(
                    IconKind::ToolbarLaunch,
                    icons::CODE_IDE,
                    "启动 Antigravity IDE",
                    "启动 Antigravity IDE",
                    || false,
                    move || store::launch_target_app(LaunchTarget::Ide),
                ))
                .child(icon_action_with_tip(
                    IconKind::ToolbarLaunch,
                    icons::TERMINAL,
                    "启动 Antigravity CLI",
                    "启动 Antigravity CLI (agy)",
                    || false,
                    move || store::launch_target_app(LaunchTarget::Cli),
                )),
        )
}
