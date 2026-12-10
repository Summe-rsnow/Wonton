//! Virtualized account card cell with zero per-row local UI signals and
//! `reduce_motion()`-aware drag-to-reorder support.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_core::Cursor;

use crate::format;
use crate::google::{AccountTier, ModelQuota};
use crate::launch::LaunchTarget;
use crate::store;
use crate::ui::{
    card, checkbox, divider, hint_tooltip, icon_action, icon_action_disabled,
    icon_action_spinning_with_tip, icons, quota_row, status_badge, tier_badge, IconKind, ValueTone,
};

const ROW_GAP: f32 = 8.0;
const ESTIMATED_ROW_HEIGHT: f32 = 140.0;
const DRAG_OVERSHOOT: f32 = 10.0;
const SLOT_HYSTERESIS: f32 = 2.0;
const REORDER_ANIM_MS: f32 = 140.0;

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

/// Lightweight drag-to-reorder controller compatible with `virtual_list` cell recycling.
#[derive(Clone)]
pub(super) struct VirtualDragReorder {
    pub(super) dragging_id: Signal<Option<u32>>,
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

        let instant = untracked(reduce_motion);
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
                animate_offset(&motion.offset_y, target_shift, instant);
            }
        }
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
        let instant = untracked(reduce_motion);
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
                        animate_offset(&motion.offset_y, 0.0, false);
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
                animate_offset(&motion.offset_y, 0.0, instant);
            }
        }
        self.dragging_id.set(None);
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
        let instant = untracked(reduce_motion);
        let mut motions = self.motions.borrow_mut();
        for motion in motions.values_mut() {
            motion.last_shift = 0.0;
            animate_offset(&motion.offset_y, 0.0, instant);
        }
        drop(motions);
        self.dragging_id.set(None);
    }
}

fn animate_offset(value: &AnimatedValue, to: f32, instant: bool) {
    if instant {
        value.set(to);
    } else {
        value.timing(to, REORDER_ANIM_MS, Easing::EaseOut);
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
    let account = computed(move || store::account_card_view_at(at.index()));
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

    let drag_layout = drag.clone();
    let drag_card_grant = drag.clone();
    let drag_card_move = drag.clone();
    let drag_card_release = drag.clone();
    let drag_card_terminate = drag.clone();
    let drag_grip_grant = drag.clone();
    let drag_grip_move = drag.clone();
    let drag_grip_release = drag.clone();
    let drag_grip_terminate = drag.clone();

    let grip = view()
        .w(px(22.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .items_center()
        .justify_center()
        .cursor(Cursor::Grab)
        .hover(|s| s.bg(move || theme().muted))
        .style_when(is_dragging, |s| {
            s.cursor(Cursor::Grabbing).bg(move || theme().muted)
        })
        .accessible(true)
        .label("拖动排序")
        .tooltip(hint_tooltip("拖拽调整顺序"))
        .claim_touches(TouchClaim::on_start().ask(|request: &ClaimRequest| {
            if store::account_count() >= 2 {
                request.claim();
            }
        }))
        .keep_touches(true)
        .on_responder_grant(move |event: &ResponderEvent| {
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
                theme().foreground
            } else {
                theme().muted_foreground
            }
        }));

    card()
        .bind_translate_y(&offset_y)
        .z_index(move || if is_dragging() { 20 } else { 0 })
        .style_when(is_dragging, |s| {
            s.cursor(Cursor::Grabbing)
                .border_color(move || theme().primary)
                .shadow_lg()
        })
        .style_when(
            move || !is_dragging() && account.with(|a| a.as_ref().is_some_and(|a| a.is_last_used)),
            |s| s.border_color(move || theme().primary.opacity(0.45)),
        )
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
                if store::account_count() >= 2 {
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
                    move || store::is_selected(id()),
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
                        .text_color(move || theme().foreground),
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
                .child(when(
                    move || account.with(|a| a.as_ref().is_some_and(|a| a.is_last_used)),
                    || status_badge("上次使用", ValueTone::Info),
                ))
                .child(when(
                    move || account.with(|a| a.as_ref().is_some_and(|a| a.needs_login)),
                    || status_badge("需重新登录", ValueTone::Bad),
                ))
                .child(view().flex_1())
                .child(
                    text(age)
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .children(client_launch_buttons(id))
                        .child(
                            view()
                                .w(px(1.0))
                                .h(px(14.0))
                                .mx(px(2.0))
                                .bg(move || theme().border),
                        )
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
                .text_color(move || theme().muted_foreground)
        }))
        .child(when(move || error().is_some(), move || {
            text(move || error().map(|error| format!("刷新失败：{error}")).unwrap_or_default())
                .text_xs()
                .text_color(move || ValueTone::Bad.color())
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
