//! Virtualized account card cell with zero per-row local UI signals,
//! Bento 2.0 semantic surfaces, and Motion 2.0 D drag-to-reorder + keyboard move parity.

mod drag;

pub(super) use drag::VirtualDragReorder;

use std::cell::Cell;
use std::rc::Rc;

use bento::motion::{MotionToken, effective_duration_for, is_reduced_motion};
use nsh_base::theme;
use nsh_core::Cursor;
use nsh_core::prelude::*;

use crate::format;
use crate::google::{AccountTier, ModelQuota};
use crate::launch::LaunchTarget;
use crate::store;
use crate::ui::{
    BorderRole, IconKind, RadiusTier, SurfaceRole, TextRole, ValueTone, border_color, card,
    checkbox, divider, focus_ring, hint_tooltip, icon_action, icon_action_disabled,
    icon_action_spinning_with_tip, icons, quota_row, radius_tier, status_badge, surface_color,
    text_color_role, tier_badge, toolbar_separator,
};

/// One virtualized account card cell. Every value is bound via memoized
/// UI-only view projection keyed by `at.index()` with zero per-row local signals.
pub(in crate::shell) fn account_card(
    at: Position,
    clock: Signal<i64>,
    drag: VirtualDragReorder,
    pending_delete: Signal<Option<Vec<u32>>>,
) -> impl IntoElement {
    let offset_y = animated_value(0.0);
    let account = computed(move || store::filtered_account_card_view_at(at.index()));
    let id = move || account.with(|a| a.as_ref().map_or(0, |a| a.id));

    let bound_id = Rc::new(Cell::new(0_u32));
    {
        let drag_reg = drag.clone();
        let bound_id = Rc::clone(&bound_id);
        effect(move || {
            let cur = id();
            let prev = bound_id.get();
            if cur != prev {
                if prev != 0 {
                    drag_reg.unregister(prev);
                }
                if cur != 0 {
                    drag_reg.register_motion(cur, offset_y);
                    if untracked(|| drag_reg.dragging_id.get()) != Some(cur) {
                        offset_y.set(0.0);
                    }
                }
                bound_id.set(cur);
            }
        });
    }
    {
        let drag_cleanup = drag.clone();
        let bound_id = Rc::clone(&bound_id);
        cleanup(move || {
            let prev = bound_id.get();
            if prev != 0 {
                drag_cleanup.unregister(prev);
            }
        });
    }

    let now_ms = move || clock.get();
    let email = move || account.with(|a| a.as_ref().map(|a| a.email.clone()).unwrap_or_default());
    let select_label = move || {
        SharedString::from(format!(
            "选择 {}",
            account.with(|a| a.as_ref().map(|a| a.email.clone()).unwrap_or_default())
        ))
    };
    let age = move || {
        account
            .with(|a| {
                a.as_ref()
                    .map(|a| format::age_label(a.fetched_at, now_ms()))
            })
            .unwrap_or_default()
    };
    let models = computed(move || {
        account.with(|a| a.as_ref().map(|a| a.models.clone()).unwrap_or_default())
    });
    let error = move || account.with(|a| a.as_ref().and_then(|a| a.error.clone()));

    let dragging_id = drag.dragging_id;
    let is_dragging = move || {
        let cur = id();
        cur != 0 && dragging_id.get() == Some(cur)
    };
    {
        let dragging_check = drag.dragging_id;
        effect(move || {
            if is_reduced_motion() && dragging_check.get().is_none() {
                offset_y.set(0.0);
            }
        });
    }
    let can_reorder =
        move || store::search_query().trim().is_empty() && store::account_count() >= 2;
    let is_selected = move || {
        let cur = id();
        cur != 0 && store::is_selected(cur)
    };
    let is_last_used = move || account.with(|a| a.as_ref().is_some_and(|a| a.is_last_used));

    let insertion = drag.insertion;
    let show_top_insertion = move || {
        let cur = id();
        let row_idx = at.index();
        insertion.get().is_some_and(|ins| {
            ins.id != cur && ins.to_index < ins.from_index && ins.to_index == row_idx
        })
    };
    let show_bottom_insertion = move || {
        let cur = id();
        let row_idx = at.index();
        insertion.get().is_some_and(|ins| {
            ins.id != cur && ins.to_index > ins.from_index && ins.to_index == row_idx
        })
    };

    let drag_layout = drag.clone();
    let drag_card_grant = drag.clone();
    let drag_card_move = drag.clone();
    let drag_card_release = drag.clone();
    let drag_card_terminate = drag.clone();
    let drag_grip_grant = drag.clone();
    let drag_grip_move = drag.clone();
    let drag_grip_release = drag.clone();
    let drag_grip_terminate = drag.clone();
    let drag_grip_focus = drag.clone();
    let drag_grip_blur = drag.clone();

    let grip_ref = element_ref();
    let grip_ref_press = grip_ref;
    let grip = view()
        .element_ref(&grip_ref)
        .w(px(22.0))
        .h(px(24.0))
        .rounded(move || radius_tier(RadiusTier::Sm))
        .items_center()
        .justify_center()
        .focusable(true)
        .role(AccessibilityRole::Button)
        .label("拖动排序")
        .focus_visible(focus_ring)
        .on_press(move |_: &()| {
            grip_ref_press.focus();
        })
        .on_focus(move || {
            let cur = id();
            if cur != 0 {
                drag_grip_focus.focused_id.set(Some(cur));
            }
        })
        .on_blur(move || {
            let cur = id();
            if drag_grip_blur.focused_id.get_untracked() == Some(cur) {
                drag_grip_blur.focused_id.set(None);
            }
        })
        .style_when(can_reorder, |s| s.cursor(Cursor::Grab))
        .hover(move |s| {
            s.style_when(can_reorder, |s| {
                s.bg(move || surface_color(SurfaceRole::Inset))
            })
        })
        .style_when(move || !can_reorder(), |s| s.opacity(0.4))
        .style_when(is_dragging, |s| {
            s.cursor(Cursor::Grabbing)
                .bg(move || surface_color(SurfaceRole::Inset))
        })
        .tooltip(hint_tooltip(move || {
            if can_reorder() {
                SharedString::from("拖拽或按 ↑/↓ 调整顺序")
            } else if !store::search_query().trim().is_empty() {
                SharedString::from("清空筛选后可调整顺序")
            } else {
                SharedString::from("至少两个账号时可排序")
            }
        }))
        .claim_touches(TouchClaim::on_start().ask(|request: &ClaimRequest| {
            if store::search_query_untracked().trim().is_empty() && store::account_count() >= 2 {
                request.claim();
            }
        }))
        .keep_touches(true)
        .on_responder_grant(move |event: &ResponderEvent| {
            grip_ref.focus();
            drag_grip_grant.begin(id(), event.page.y.0);
        })
        .on_responder_move(move |event: &ResponderEvent| {
            drag_grip_move.move_to(id(), event.page.y.0);
        })
        .on_responder_release(move |_: &ResponderEvent| {
            drag_grip_release.finish(id());
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            drag_grip_terminate.cancel(id());
        })
        .child(icons::svg_icon(icons::GRIP, 14.0, move || {
            if is_dragging() {
                text_color_role(TextRole::Primary)
            } else {
                text_color_role(TextRole::Secondary)
            }
        }));

    let card_view = card()
        .bind_translate_y(&offset_y)
        .z_index(move || if is_dragging() { 20 } else { 0 })
        .transition_colors()
        .duration(move || effective_duration_for(MotionToken::Hover))
        .hover(move |s| {
            s.style_when(
                move || !is_dragging() && !is_selected(),
                |s| s.border_color(move || border_color(BorderRole::Strong)),
            )
        })
        .style_when(
            move || !is_dragging() && is_selected(),
            |s| {
                s.bg(move || theme().accent.opacity(0.28))
                    .border_color(move || theme().primary.opacity(0.65))
            },
        )
        .style_when(
            move || !is_dragging() && !is_selected() && is_last_used(),
            |s| s.border_color(move || theme().primary.opacity(0.45)),
        )
        .style_when(is_dragging, |s| {
            s.cursor(Cursor::Grabbing)
                .bg(move || surface_color(SurfaceRole::Overlay))
                .border_color(move || border_color(BorderRole::Focus))
                .shadow_lg()
        })
        .on_layout(move |bounds: &Bounds<Points>| {
            let cur = account.with_untracked(|a| a.as_ref().map_or(0, |a| a.id));
            if cur != 0 {
                drag_layout.record_height(cur, bounds.size.height.0);
            }
        })
        .claim_touches(
            TouchClaim::on_pan(PanActivation {
                active_offset_y: Some(px(8.0)),
                ..PanActivation::default()
            })
            .ask(|request: &ClaimRequest| {
                if store::search_query_untracked().trim().is_empty() && store::account_count() >= 2
                {
                    request.claim();
                }
            }),
        )
        .keep_touches(true)
        .on_responder_grant(move |event: &ResponderEvent| {
            drag_card_grant.begin(id(), event.page.y.0);
        })
        .on_responder_move(move |event: &ResponderEvent| {
            drag_card_move.move_to(id(), event.page.y.0);
        })
        .on_responder_release(move |_: &ResponderEvent| {
            drag_card_release.finish(id());
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            drag_card_terminate.cancel(id());
        })
        .child(
            view()
                .h(px(28.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(grip)
                .child(checkbox(
                    is_selected,
                    || false,
                    select_label,
                    None,
                    move |_| store::toggle_select(id()),
                ))
                .child(
                    text(email)
                        .min_w(px(60.0))
                        .flex_shrink(1.0)
                        .number_of_lines(1)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || text_color_role(TextRole::Primary)),
                )
                .child(when(
                    move || account.with(|a| a.as_ref().and_then(|a| a.tier).is_some()),
                    move || {
                        tier_badge(move || {
                            account
                                .with(|a| a.as_ref().and_then(|a| a.tier))
                                .unwrap_or(AccountTier::Free)
                        })
                    },
                ))
                .child(when(is_last_used, || {
                    status_badge("上次使用", ValueTone::Info)
                }))
                .child(when(
                    move || account.with(|a| a.as_ref().is_some_and(|a| a.needs_login)),
                    || status_badge("需重新登录", ValueTone::Bad),
                ))
                .child(view().flex_1())
                .child(
                    text(age)
                        .min_w(px(52.0))
                        .flex_shrink_0()
                        .text_right()
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || text_color_role(TextRole::Secondary)),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .children(client_launch_buttons(id))
                        .child(toolbar_separator())
                        .child(icon_action(
                            IconKind::Subtle,
                            icons::DOWNLOAD,
                            "导出这个账号",
                            move || {
                                let cur = id();
                                if cur != 0 {
                                    store::export_accounts_action(Some(cur));
                                }
                            },
                        ))
                        .child(icon_action_spinning_with_tip(
                            IconKind::Subtle,
                            icons::REFRESH,
                            "刷新这个账号",
                            move || {
                                if account.with(|a| a.as_ref().is_some_and(|a| a.refreshing)) {
                                    "正在刷新…"
                                } else {
                                    "刷新这个账号"
                                }
                            },
                            move || account.with(|a| a.as_ref().is_some_and(|a| a.refreshing)),
                            move || account.with(|a| a.as_ref().is_some_and(|a| a.refreshing)),
                            move || {
                                let cur = id();
                                if cur != 0 {
                                    store::refresh_account_now(cur);
                                }
                            },
                        ))
                        .child(icon_action(
                            IconKind::Danger,
                            icons::TRASH,
                            "删除这个账号",
                            move || {
                                let cur = id();
                                if cur != 0 {
                                    pending_delete.set(Some(vec![cur]));
                                }
                            },
                        )),
                ),
        )
        .child(divider())
        .child(view().gap_1().child(each(
            move || models.get(),
            |model: &ModelQuota| model.name.clone(),
            move |model, _index| quota_row(move || model.get(), now_ms),
        )))
        .child(when(
            move || models.with(|m| m.is_empty()),
            move || {
                text("正在读取额度…")
                    .text_xs()
                    .text_color(move || text_color_role(TextRole::Secondary))
            },
        ))
        .child(when(
            move || error().is_some(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(icons::svg_icon(icons::ALERT_TRIANGLE, 12.0, move || {
                        ValueTone::Bad.foreground_color()
                    }))
                    .child(
                        text(move || {
                            error()
                                .map(|error| format!("刷新失败：{error}"))
                                .unwrap_or_default()
                        })
                        .text_xs()
                        .text_color(move || ValueTone::Bad.foreground_color()),
                    )
            },
        ));

    view()
        .relative()
        .child(when(is_dragging, move || {
            view()
                .test_id("drag-origin-placeholder")
                .accessible(false)
                .absolute()
                .inset_0()
                .rounded(move || radius_tier(RadiusTier::Lg))
                .border_1()
                .border_color(move || border_color(BorderRole::Focus).opacity(0.45))
                .bg(move || surface_color(SurfaceRole::Inset).opacity(0.6))
        }))
        .child(card_view)
        .child(when(show_top_insertion, move || {
            view()
                .test_id("drag-insertion-indicator")
                .accessible(false)
                .absolute()
                .top(px(-5.0))
                .left_0()
                .right_0()
                .h(px(2.0))
                .rounded_full()
                .bg(move || theme().primary)
        }))
        .child(when(show_bottom_insertion, move || {
            view()
                .test_id("drag-insertion-indicator")
                .accessible(false)
                .absolute()
                .bottom(px(-5.0))
                .left_0()
                .right_0()
                .h(px(2.0))
                .rounded_full()
                .bg(move || theme().primary)
        }))
}

fn client_launch_buttons(id: impl Fn() -> u32 + Copy + 'static) -> Vec<AnyElement> {
    let targets = [
        (
            icons::ROCKET,
            "切换至该账号并启动 Antigravity 经典版",
            LaunchTarget::Classic,
        ),
        (
            icons::CODE_IDE,
            "切换至该账号并启动 Antigravity IDE",
            LaunchTarget::Ide,
        ),
        (
            icons::TERMINAL,
            "切换至该账号并启动 Antigravity CLI (agy)",
            LaunchTarget::Cli,
        ),
    ];
    targets
        .into_iter()
        .map(move |(markup, tip, target)| {
            icon_action_disabled(
                IconKind::Launch,
                markup,
                tip,
                move || store::switching_account_id().is_some(),
                move || {
                    let cur = id();
                    if cur != 0 {
                        store::launch_account_target(cur, target);
                    }
                },
            )
            .into_element()
        })
        .collect()
}
