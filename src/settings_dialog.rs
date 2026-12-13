//! Application settings & Desktop Keymap configuration modal (`Ctrl+,`).

use bento::keymap::{KeymapRebindError, KeymapScope};
use nsh_core::prelude::*;

use crate::store;
use crate::ui::{
    action, action_sm, border_color, card, close_behavior_selector, hotkey_badge, icons,
    modal_dialog, mono_font, radius_tier, section_header, section_title_with_icon, setting_row,
    surface_color, text_color_role, text_field_reactive, BorderRole, ButtonKind, RadiusTier,
    SurfaceRole, TextRole, ValueTone,
};

#[derive(Debug, Clone, PartialEq, Event)]
pub(crate) enum SettingsDialogEvent {
    Close,
}

#[component]
pub(crate) fn SettingsDialog(cx: Scope<SettingsDialogEvent>) -> impl IntoElement {
    let editing_action: Signal<Option<String>> = signal(None);
    let draft = signal(String::new());
    let error_msg: Signal<Option<String>> = signal(None);
    let conflict_shortcut: Signal<Option<String>> = signal(None);
    let rebind_input_ref = element_ref();

    cleanup(|| store::set_keymap_recording(false));

    effect(move || {
        if !store::is_keymap_recording() && editing_action.get_untracked().is_some() {
            editing_action.set(None);
            error_msg.set(None);
            conflict_shortcut.set(None);
        }
    });

    let cancel_edit = move || {
        editing_action.set(None);
        error_msg.set(None);
        conflict_shortcut.set(None);
        store::set_keymap_recording(false);
    };

    let apply_rebind = move || {
        let Some(action_id) = editing_action.get_untracked() else {
            return;
        };
        let raw = draft.get_untracked();
        match store::rebind_desktop_shortcut(&action_id, &raw) {
            Ok(()) => {
                cancel_edit();
            }
            Err(KeymapRebindError::Conflict {
                existing_title_zh,
                normalized_shortcut,
                ..
            }) => {
                conflict_shortcut.set(Some(normalized_shortcut.clone()));
                error_msg.set(Some(format!(
                    "快捷键 {normalized_shortcut} 与「{existing_title_zh}」冲突"
                )));
            }
            Err(KeymapRebindError::Validation(err)) => {
                conflict_shortcut.set(None);
                error_msg.set(Some(format!("无效或系统保留快捷键：{err}")));
            }
            Err(err) => {
                conflict_shortcut.set(None);
                error_msg.set(Some(err.to_string()));
            }
        }
    };

    let replace_conflict = move || {
        let Some(action_id) = editing_action.get_untracked() else {
            return;
        };
        let Some(shortcut) = conflict_shortcut.get_untracked() else {
            return;
        };
        if store::replace_desktop_shortcut_conflicts(&action_id, &shortcut).is_ok() {
            cancel_edit();
        }
    };

    modal_dialog(
        560.0,
        move || {
            if store::is_keymap_recording() {
                cancel_edit();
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
                        text("配置关闭窗口行为与应用内键盘快捷键（输入法组合与弹窗录入期间自动隔离全局命令）。")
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
                            .child(settings_window_section())
                            .child(settings_keymap_section(
                                editing_action,
                                draft,
                                error_msg,
                                conflict_shortcut,
                                rebind_input_ref,
                                cancel_edit,
                                apply_rebind,
                                replace_conflict,
                            )),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .justify_end()
                    .child(action(ButtonKind::Ghost, "关闭", move || {
                        cancel_edit();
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

#[allow(clippy::too_many_arguments)]
fn settings_keymap_section(
    editing_action: Signal<Option<String>>,
    draft: Signal<String>,
    error_msg: Signal<Option<String>>,
    conflict_shortcut: Signal<Option<String>>,
    rebind_input_ref: ElementRef,
    cancel_edit: impl Fn() + Copy + 'static,
    apply_rebind: impl Fn() + Copy + 'static,
    replace_conflict: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let actions_meta: Vec<(String, String, &'static str)> = store::desktop_keymap().read(|reg| {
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
                .child(section_title_with_icon(icons::KEYBOARD, "应用内快捷键 (Keymap)"))
                .child(action_sm(ButtonKind::Ghost, "恢复全部默认", move || {
                    cancel_edit();
                    store::reset_all_desktop_shortcuts();
                })),
        )
        .child(
            view()
                .gap_1p5()
                .children(actions_meta.into_iter().map(move |(action_id, title, scope_label)| {
                    let id_badge = action_id.clone();
                    let id_start = action_id.clone();
                    let id_unbind = action_id.clone();
                    let id_reset = action_id.clone();
                    let id_is_editing = action_id.clone();
                    let id_is_editing_err = action_id.clone();
                    let title_for_a11y = title.clone();
                    let input_ref_focus = rebind_input_ref;

                    view()
                        .test_id(&format!("keymap-row-{action_id}"))
                        .px_3()
                        .py_2()
                        .gap_2()
                        .rounded(move || radius_tier(RadiusTier::Md))
                        .border_1()
                        .border_color(move || border_color(BorderRole::Subtle))
                        .bg(move || surface_color(SurfaceRole::Base))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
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
                                                .text_color(move || {
                                                    text_color_role(TextRole::Secondary)
                                                }),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .child(hotkey_badge(move || {
                                            store::desktop_keymap_label(&id_badge)
                                                .unwrap_or_else(|| "未绑定".to_owned())
                                        }))
                                        .child(action_sm(ButtonKind::Secondary, "改绑", move || {
                                            let current_raw = store::desktop_keymap().read(|reg| {
                                                reg.effective_shortcut(&id_start)
                                                    .unwrap_or_default()
                                                    .to_owned()
                                            });
                                            editing_action.set(Some(id_start.clone()));
                                            draft.set(current_raw);
                                            error_msg.set(None);
                                            conflict_shortcut.set(None);
                                            store::set_keymap_recording(true);
                                            input_ref_focus.focus();
                                        }))
                                        .child(action_sm(ButtonKind::Ghost, "解绑", move || {
                                            if editing_action.get_untracked().as_deref()
                                                == Some(id_unbind.as_str())
                                            {
                                                cancel_edit();
                                            }
                                            let _ = store::unbind_desktop_shortcut(&id_unbind);
                                        }))
                                        .child(action_sm(ButtonKind::Ghost, "重置", move || {
                                            if editing_action.get_untracked().as_deref()
                                                == Some(id_reset.as_str())
                                            {
                                                cancel_edit();
                                            }
                                            let _ = store::reset_desktop_shortcut(&id_reset);
                                        })),
                                ),
                        )
                        .child(when(
                            move || editing_action.get().as_deref() == Some(id_is_editing.as_str()),
                            move || {
                                let title_label = title_for_a11y.clone();
                                let apply_submit = apply_rebind;
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text_field_reactive(
                                            move || draft.get(),
                                            "输入组合键 (如 ctrl+shift+r)".to_owned(),
                                            format!("输入 {title_label} 快捷键"),
                                            move |val| {
                                                draft.set(val.to_owned());
                                                error_msg.set(None);
                                                conflict_shortcut.set(None);
                                            },
                                        )
                                        .element_ref(&rebind_input_ref)
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .font_family(mono_font)
                                        .on_key_down(move |ev: &KeyEvent| {
                                            if ev.key == "Escape" {
                                                cancel_edit();
                                            }
                                        })
                                        .on_submit(move |_: &str| apply_submit()),
                                    )
                                    .child(action_sm(ButtonKind::Primary, "应用", apply_rebind))
                                    .child(action_sm(ButtonKind::Ghost, "取消", cancel_edit))
                            },
                        ))
                        .child(when(
                            move || {
                                editing_action.get().as_deref()
                                    == Some(id_is_editing_err.as_str())
                                    && error_msg.get().is_some()
                            },
                            move || {
                                view()
                                    .px_2p5()
                                    .py_1p5()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .rounded(move || radius_tier(RadiusTier::Sm))
                                    .border_1()
                                    .border_color(move || ValueTone::Warn.color().opacity(0.45))
                                    .bg(move || ValueTone::Warn.surface_color())
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_row()
                                            .items_center()
                                            .gap_1p5()
                                            .child(icons::svg_icon(
                                                icons::ALERT_TRIANGLE,
                                                13.0,
                                                move || ValueTone::Warn.foreground_color(),
                                            ))
                                            .child(
                                                text(move || error_msg.get().unwrap_or_default())
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_xs()
                                                    .text_color(move || {
                                                        ValueTone::Warn.foreground_color()
                                                    }),
                                            ),
                                    )
                                    .child(when(
                                        move || conflict_shortcut.get().is_some(),
                                        move || {
                                            action_sm(
                                                ButtonKind::Secondary,
                                                "替换冲突",
                                                replace_conflict,
                                            )
                                        },
                                    ))
                            },
                        ))
                })),
        )
}
