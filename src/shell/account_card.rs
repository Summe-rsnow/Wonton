//! Virtualized account card cell with zero per-row local UI signals,
//! Bento 2.0 semantic surfaces, and Motion 2.0 `D` drag-to-reorder + keyboard move parity.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use bento::motion::{
    drag_release_spring, effective_duration_for, is_reduced_motion, trigger_layout_animation,
    MotionToken, SELECTION_MS,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_core::Cursor;

use crate::format;
use crate::google::{AccountTier, ModelQuota};
use crate::launch::LaunchTarget;
use crate::store;
use crate::ui::{
    border_color, card, checkbox, divider, focus_ring, hint_tooltip, icon_action,
    icon_action_disabled, icon_action_spinning_with_tip, icons, quota_row, radius_tier,
    status_badge, surface_color, text_color_role, tier_badge, toolbar_separator, BorderRole,
    IconKind, RadiusTier, SurfaceRole, TextRole, ValueTone,
};

const ROW_GAP: f32 = 8.0;
const ESTIMATED_ROW_HEIGHT: f32 = 140.0;
const DRAG_OVERSHOOT: f32 = 10.0;
const SLOT_HYSTERESIS: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DragInsertion {
    pub(super) id: u32,
    pub(super) from_index: usize,
    pub(super) to_index: usize,
}

#[derive(Debug, Clone)]
struct CardSlot {
    id: u32,
    y: f32,
    height: f32,
}

#[derive(Clone)]
struct CardMotion {
    offset_y: AnimatedValue,
    last_shift: f32,
}

#[derive(Debug, Clone)]
struct ActiveDrag {
    id: u32,
    start_page_y: f32,
    dy: f32,
    from_index: usize,
    to_index: usize,
    dragged_span: f32,
    slots: Vec<CardSlot>,
    min_dy: f32,
    max_dy: f32,
}

/// Lightweight drag-to-reorder controller compatible with `list` cell recycling,
/// Motion 2.0 `D` critically damped release springs, insertion indicators, and keyboard parity.
#[derive(Clone)]
pub(super) struct VirtualDragReorder {
    pub(super) dragging_id: Signal<Option<u32>>,
    pub(super) focused_id: Signal<Option<u32>>,
    pub(super) insertion: Signal<Option<DragInsertion>>,
    get_ids: Rc<dyn Fn() -> Vec<u32>>,
    on_reorder: Rc<dyn Fn(u32, usize)>,
    heights: Rc<RefCell<HashMap<u32, f32>>>,
    motions: Rc<RefCell<HashMap<u32, CardMotion>>>,
    active: Rc<RefCell<Option<ActiveDrag>>>,
}

impl VirtualDragReorder {
    pub(super) fn new(
        get_ids: impl Fn() -> Vec<u32> + 'static,
        on_reorder: impl Fn(u32, usize) + 'static,
    ) -> Self {
        Self {
            dragging_id: signal(None),
            focused_id: signal(None),
            insertion: signal(None),
            get_ids: Rc::new(get_ids),
            on_reorder: Rc::new(on_reorder),
            heights: Rc::new(RefCell::new(HashMap::new())),
            motions: Rc::new(RefCell::new(HashMap::new())),
            active: Rc::new(RefCell::new(None)),
        }
    }

    fn register_motion(&self, id: u32, offset_y: AnimatedValue) {
        self.motions.borrow_mut().insert(
            id,
            CardMotion {
                offset_y,
                last_shift: 0.0,
            },
        );
    }

    fn unregister(&self, id: u32) {
        self.motions.borrow_mut().remove(&id);
        if self.focused_id.get_untracked() == Some(id) {
            self.focused_id.set(None);
        }
        let removed_active = self.active.borrow().as_ref().is_some_and(|d| d.id == id);
        if removed_active {
            self.cancel(id);
        }
    }

    fn record_height(&self, id: u32, height: f32) {
        if height.is_finite() && height > 0.0 {
            self.heights.borrow_mut().insert(id, height);
        }
    }

    fn begin(&self, id: u32, page_y: f32) {
        if id == 0 {
            return;
        }
        let ids = (self.get_ids)();
        if ids.len() < 2 {
            return;
        }
        let heights = self.heights.borrow();
        let mut cursor_y = 0.0_f32;
        let slots: Vec<CardSlot> = ids
            .iter()
            .map(|&item_id| {
                let height = heights.get(&item_id).copied().unwrap_or(ESTIMATED_ROW_HEIGHT);
                let slot = CardSlot {
                    id: item_id,
                    y: cursor_y,
                    height,
                };
                cursor_y += height + ROW_GAP;
                slot
            })
            .collect();
        drop(heights);

        let Some(from_index) = slots.iter().position(|slot| slot.id == id) else {
            return;
        };
        let dragged = &slots[from_index];
        let first_top = slots.first().map(|s| s.y).unwrap_or(0.0);
        let last_bottom = slots
            .last()
            .map(|s| s.y + s.height)
            .unwrap_or(dragged.y + dragged.height);
        let min_dy = (first_top - dragged.y - DRAG_OVERSHOOT).min(0.0);
        let max_dy = (last_bottom - (dragged.y + dragged.height) + DRAG_OVERSHOOT).max(0.0);

        for motion in self.motions.borrow_mut().values_mut() {
            motion.last_shift = 0.0;
            motion.offset_y.set(0.0);
        }

        *self.active.borrow_mut() = Some(ActiveDrag {
            id,
            start_page_y: page_y,
            dy: 0.0,
            from_index,
            to_index: from_index,
            dragged_span: dragged.height + ROW_GAP,
            slots,
            min_dy,
            max_dy,
        });
        self.dragging_id.set(Some(id));
        self.insertion.set(Some(DragInsertion {
            id,
            from_index,
            to_index: from_index,
        }));
    }

    fn move_to(&self, id: u32, page_y: f32) {
        let mut active_ref = self.active.borrow_mut();
        let Some(drag) = active_ref.as_mut() else {
            return;
        };
        if drag.id != id {
            return;
        }
        let dy = (page_y - drag.start_page_y).clamp(drag.min_dy, drag.max_dy);
        drag.dy = dy;

        if let Some(motion) = self.motions.borrow().get(&id) {
            motion.offset_y.set(dy);
        }

        let drag_center = drag.slots[drag.from_index].y
            + drag.slots[drag.from_index].height * 0.5
            + dy;
        let next_to = target_index_for_center(
            drag.from_index,
            drag.to_index,
            drag_center,
            &drag.slots,
        );
        if next_to == drag.to_index {
            return;
        }
        drag.to_index = next_to;
        self.insertion.set(Some(DragInsertion {
            id,
            from_index: drag.from_index,
            to_index: next_to,
        }));

        let instant = untracked(is_reduced_motion);
        let mut motions = self.motions.borrow_mut();
        for (idx, slot) in drag.slots.iter().enumerate() {
            if slot.id == id {
                continue;
            }
            let target_shift =
                sibling_shift_for(idx, drag.from_index, next_to, drag.dragged_span);
            if let Some(motion) = motions.get_mut(&slot.id)
                && (motion.last_shift - target_shift).abs() > 0.5
            {
                motion.last_shift = target_shift;
                animate_sibling_offset(&motion.offset_y, target_shift, instant);
            }
        }
    }

    /// Keyboard-equivalent reorder helper moving `id` by `delta` (`-1` up, `+1` down)
    /// within list bounds, invoking `on_reorder` with a one-shot `L` layout transition.
    pub(super) fn move_by_step(&self, id: u32, delta: isize) -> bool {
        if delta == 0 || id == 0 {
            return false;
        }
        let ids = (self.get_ids)();
        let Some(cur_idx) = ids.iter().position(|&item_id| item_id == id) else {
            return false;
        };
        let next_idx = (cur_idx as isize + delta).clamp(0, ids.len().saturating_sub(1) as isize)
            as usize;
        if next_idx == cur_idx {
            return false;
        }
        trigger_layout_animation(MotionToken::Layout);
        (self.on_reorder)(id, next_idx);
        true
    }

    fn finish(&self, id: u32) {
        let taken = {
            let mut active = self.active.borrow_mut();
            if active.as_ref().is_some_and(|drag| drag.id == id) {
                active.take()
            } else {
                None
            }
        };
        let Some(drag) = taken else {
            return;
        };
        let instant = untracked(is_reduced_motion);
        let reordered = drag.to_index != drag.from_index;

        if reordered {
            let start_slot_y = drag.slots[drag.from_index].y;
            let final_slot_y = simulated_slot_y(drag.from_index, drag.to_index, &drag.slots);
            let residual = drag.dy - (final_slot_y - start_slot_y);

            let mut motions = self.motions.borrow_mut();
            for (slot_id, motion) in motions.iter_mut() {
                motion.last_shift = 0.0;
                if *slot_id == drag.id {
                    if !instant && residual.abs() > 0.5 {
                        motion.offset_y.set(residual);
                        animate_release_spring(&motion.offset_y, 0.0, false);
                    } else {
                        motion.offset_y.set(0.0);
                    }
                } else {
                    motion.offset_y.set(0.0);
                }
            }
            drop(motions);
            (self.on_reorder)(drag.id, drag.to_index);
        } else {
            let mut motions = self.motions.borrow_mut();
            for motion in motions.values_mut() {
                motion.last_shift = 0.0;
                animate_release_spring(&motion.offset_y, 0.0, instant);
            }
        }
        self.dragging_id.set(None);
        self.insertion.set(None);
    }

    fn cancel(&self, id: u32) {
        let taken = {
            let mut active = self.active.borrow_mut();
            if active.as_ref().is_some_and(|drag| drag.id == id) {
                active.take()
            } else {
                None
            }
        };
        if taken.is_none() {
            return;
        }
        let instant = untracked(is_reduced_motion);
        let mut motions = self.motions.borrow_mut();
        for motion in motions.values_mut() {
            motion.last_shift = 0.0;
            animate_release_spring(&motion.offset_y, 0.0, instant);
        }
        drop(motions);
        self.dragging_id.set(None);
        self.insertion.set(None);
    }

    pub(super) fn cancel_active(&self) -> bool {
        let active_id = self.active.borrow().as_ref().map(|d| d.id);
        if let Some(id) = active_id {
            self.cancel(id);
            true
        } else {
            false
        }
    }
}

fn animate_sibling_offset(value: &AnimatedValue, to: f32, instant: bool) {
    if instant {
        value.set(to);
    } else {
        value.timing(to, SELECTION_MS, Easing::EaseInOut);
    }
}

fn animate_release_spring(value: &AnimatedValue, to: f32, instant: bool) {
    if instant {
        value.set(to);
    } else {
        value.spring(to, drag_release_spring());
    }
}

fn simulated_slot_y(from_index: usize, to_index: usize, slots: &[CardSlot]) -> f32 {
    let mut cursor_y = 0.0_f32;
    let mut placed = 0usize;
    for (idx, slot) in slots.iter().enumerate() {
        if idx == from_index {
            continue;
        }
        if placed == to_index {
            return cursor_y;
        }
        cursor_y += slot.height + ROW_GAP;
        placed += 1;
    }
    cursor_y
}

fn target_index_for_center(
    from_index: usize,
    current_to: usize,
    drag_center: f32,
    slots: &[CardSlot],
) -> usize {
    if slots.is_empty() {
        return 0;
    }
    let dragged_half = slots[from_index].height * 0.5;
    let center_at = |k: usize| simulated_slot_y(from_index, k, slots) + dragged_half;
    let mut best_index = current_to.min(slots.len() - 1);
    let mut best_dist = (drag_center - center_at(best_index)).abs();
    let current_dist = best_dist;

    for k in 0..slots.len() {
        let dist = (drag_center - center_at(k)).abs();
        if dist < best_dist {
            best_dist = dist;
            best_index = k;
        }
    }

    if best_index != current_to && best_dist + SLOT_HYSTERESIS < current_dist {
        best_index
    } else {
        current_to
    }
}

fn sibling_shift_for(index: usize, from_index: usize, to_index: usize, dragged_span: f32) -> f32 {
    if from_index < index && index <= to_index {
        -dragged_span
    } else if to_index <= index && index < from_index {
        dragged_span
    } else {
        0.0
    }
}

/// One virtualized account card cell. Every value is bound via memoized
/// UI-only view projection keyed by `at.index()` with zero per-row local signals.
pub(super) fn account_card(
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
            .with(|a| a.as_ref().map(|a| format::age_label(a.fetched_at, now_ms())))
            .unwrap_or_default()
    };
    let models = computed(move || account.with(|a| a.as_ref().map(|a| a.models.clone()).unwrap_or_default()));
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
    let can_reorder = move || store::search_query().trim().is_empty() && store::account_count() >= 2;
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
        .child(when(move || models.with(|m| m.is_empty()), move || {
            text("正在读取额度…")
                .text_xs()
                .text_color(move || text_color_role(TextRole::Secondary))
        }))
        .child(when(move || error().is_some(), move || {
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
        }));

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
