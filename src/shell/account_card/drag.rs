//! Drag-to-reorder state machine for virtualized account cards (Motion 2.0 D release spring + keyboard parity).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use bento::motion::{
    MotionToken, SELECTION_MS, drag_release_spring, is_reduced_motion, trigger_layout_animation,
};
use nsh_core::prelude::*;

const ROW_GAP: f32 = 8.0;
const ESTIMATED_ROW_HEIGHT: f32 = 140.0;
const DRAG_OVERSHOOT: f32 = 10.0;
const SLOT_HYSTERESIS: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::shell) struct DragInsertion {
    pub(in crate::shell) id: u32,
    pub(in crate::shell) from_index: usize,
    pub(in crate::shell) to_index: usize,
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
pub(in crate::shell) struct VirtualDragReorder {
    pub(in crate::shell) dragging_id: Signal<Option<u32>>,
    pub(in crate::shell) focused_id: Signal<Option<u32>>,
    pub(in crate::shell) insertion: Signal<Option<DragInsertion>>,
    get_ids: Rc<dyn Fn() -> Vec<u32>>,
    on_reorder: Rc<dyn Fn(u32, usize)>,
    heights: Rc<RefCell<HashMap<u32, f32>>>,
    motions: Rc<RefCell<HashMap<u32, CardMotion>>>,
    active: Rc<RefCell<Option<ActiveDrag>>>,
}

impl VirtualDragReorder {
    pub(in crate::shell) fn new(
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

    pub(super) fn register_motion(&self, id: u32, offset_y: AnimatedValue) {
        self.motions.borrow_mut().insert(
            id,
            CardMotion {
                offset_y,
                last_shift: 0.0,
            },
        );
    }

    pub(super) fn unregister(&self, id: u32) {
        self.motions.borrow_mut().remove(&id);
        if self.focused_id.get_untracked() == Some(id) {
            self.focused_id.set(None);
        }
        let removed_active = self.active.borrow().as_ref().is_some_and(|d| d.id == id);
        if removed_active {
            self.cancel(id);
        }
    }

    pub(super) fn record_height(&self, id: u32, height: f32) {
        if height.is_finite() && height > 0.0 {
            self.heights.borrow_mut().insert(id, height);
        }
    }

    pub(super) fn begin(&self, id: u32, page_y: f32) {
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
                let height = heights
                    .get(&item_id)
                    .copied()
                    .unwrap_or(ESTIMATED_ROW_HEIGHT);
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

    pub(super) fn move_to(&self, id: u32, page_y: f32) {
        let (dy, reorder_update) = {
            let mut active_ref = self.active.borrow_mut();
            let Some(drag) = active_ref.as_mut() else {
                return;
            };
            if drag.id != id {
                return;
            }
            let dy = (page_y - drag.start_page_y).clamp(drag.min_dy, drag.max_dy);
            drag.dy = dy;

            let drag_center =
                drag.slots[drag.from_index].y + drag.slots[drag.from_index].height * 0.5 + dy;
            let next_to =
                target_index_for_center(drag.from_index, drag.to_index, drag_center, &drag.slots);
            if next_to == drag.to_index {
                (dy, None)
            } else {
                drag.to_index = next_to;
                (
                    dy,
                    Some((
                        drag.from_index,
                        next_to,
                        drag.dragged_span,
                        drag.slots.clone(),
                    )),
                )
            }
        };

        if let Some(motion) = self.motions.borrow().get(&id) {
            motion.offset_y.set(dy);
        }

        let Some((from_index, next_to, dragged_span, slots)) = reorder_update else {
            return;
        };
        self.insertion.set(Some(DragInsertion {
            id,
            from_index,
            to_index: next_to,
        }));

        let instant = untracked(is_reduced_motion);
        let mut motions = self.motions.borrow_mut();
        for (idx, slot) in slots.iter().enumerate() {
            if slot.id == id {
                continue;
            }
            let target_shift = sibling_shift_for(idx, from_index, next_to, dragged_span);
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
    pub(in crate::shell) fn move_by_step(&self, id: u32, delta: isize) -> bool {
        if delta == 0 || id == 0 {
            return false;
        }
        let ids = (self.get_ids)();
        let Some(cur_idx) = ids.iter().position(|&item_id| item_id == id) else {
            return false;
        };
        let next_idx =
            (cur_idx as isize + delta).clamp(0, ids.len().saturating_sub(1) as isize) as usize;
        if next_idx == cur_idx {
            return false;
        }
        trigger_layout_animation(MotionToken::Layout);
        (self.on_reorder)(id, next_idx);
        true
    }

    pub(super) fn finish(&self, id: u32) {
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

    pub(super) fn cancel(&self, id: u32) {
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

    pub(in crate::shell) fn cancel_active(&self) -> bool {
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
