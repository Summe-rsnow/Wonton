//! Application settings & Desktop Keymap configuration modal (`Ctrl+,`, `ISSUE-004`).

use bento::keymap::KeymapScope;
use nsh_core::prelude::*;

use crate::store;
use crate::ui::{
    BorderRole, ButtonKind, RadiusTier, SurfaceRole, TextRole, action, action_sm, border_color,
    card, close_behavior_selector, icons, modal_dialog, radius_tier, section_header,
    section_title_with_icon, setting_row, shortcut_recorder_button, surface_color, text_color_role,
};

#[derive(Debug, Clone, PartialEq, Event)]
pub(crate) enum SettingsDialogEvent {
    Close,
}

#[component]
pub(crate) fn SettingsDialog(cx: Scope<SettingsDialogEvent>) -> impl IntoElement {
    cleanup(|| store::set_keymap_recording(false));

    modal_dialog(
        560.0,
        move || {
            if store::is_keymap_recording() {
                store::set_keymap_recording(false);
            } else {
                cx.emit(SettingsDialogEvent::Close);
            }
        },
        view()
            .gap_4()
            .child(
                view()
                    .gap_1()
                    .child(section_header("应用设置"))
                    .child(
                        text("配置关闭窗口行为与应用内键盘快捷键（点击胶囊即可按键录制，输入法组合与弹窗录入期间自动隔离全局命令）。")
                            .text_xs()
                            .text_color(move || text_color_role(TextRole::Secondary)),
                    ),
            )
            .child(
                scroll()
                    .max_h(px(420.0))
                    .child(
                        view()
                            .gap_3()
                            .pr_2()
                            .child(settings_window_section())
                            .child(settings_keymap_section()),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .child(action(ButtonKind::Ghost, "关闭", move || {
                        store::set_keymap_recording(false);
                        cx.emit(SettingsDialogEvent::Close);
                    })),
            ),
    )
}

fn settings_window_section() -> impl IntoElement {
    card()
        .p_4()
        .gap_3()
        .child(section_title_with_icon(icons::SETTINGS, "窗口行为"))
        .child(setting_row(
            "关闭主窗口时",
            "点击关闭按钮时选择询问、最小化到托盘或退出",
            close_behavior_selector(store::close_behavior, store::set_close_behavior),
        ))
}

fn settings_keymap_section() -> impl IntoElement {
    let keymap = store::desktop_keymap();
    let actions_meta: Vec<(String, String, &'static str)> = keymap.read(|reg| {
        reg.actions()
            .iter()
            .map(|a| {
                let scope_label = match &a.scope {
                    KeymapScope::Global => "全局",
                    KeymapScope::Page(_) => "主界面",
                    KeymapScope::Modal => "弹窗",
                };
                (a.id.clone(), a.title_zh.clone(), scope_label)
            })
            .collect()
    });

    card()
        .p_4()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(section_title_with_icon(
                    icons::KEYBOARD,
                    "应用内快捷键 (Keymap)",
                ))
                .child(action_sm(
                    ButtonKind::Ghost,
                    "恢复全部默认",
                    move || {
                        store::set_keymap_recording(false);
                        store::reset_all_desktop_shortcuts();
                    },
                )),
        )
        .child(
            view().gap_1p5().children(actions_meta.into_iter().map(
                move |(action_id, title, scope_label)| {
                    view()
                        .test_id(&format!("keymap-row-{action_id}"))
                        .px_3()
                        .py_2()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .rounded(move || radius_tier(RadiusTier::Md))
                        .border_1()
                        .border_color(move || border_color(BorderRole::Subtle))
                        .bg(move || surface_color(SurfaceRole::Base))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(title)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || text_color_role(TextRole::Primary)),
                                )
                                .child(
                                    text(scope_label)
                                        .text_xs()
                                        .text_color(move || text_color_role(TextRole::Secondary)),
                                ),
                        )
                        .child(shortcut_recorder_button(
                            keymap,
                            action_id,
                            store::persist_desktop_keymap,
                        ))
                },
            )),
        )
}
