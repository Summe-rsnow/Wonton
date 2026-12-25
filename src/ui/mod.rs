//! Wonton's UI layer: re-exports the shared Bento design system and adds
//! Wonton-specific account quota bars, subscription tier badges, and icons.

pub(crate) mod icons;
mod quota;
mod surface;

pub(crate) use bento::ui::{
    BorderRole, ButtonKind, IconKind, RadiusTier, SurfaceRole, TabItem, TabStripVariant, TextRole,
    ValueTone, action, action_busy, action_disabled, action_sm, action_sm_disabled, border_color,
    card, checkbox, close_behavior_selector, confirm_dialog, divider, empty_state_with_action,
    focus_ring, hint_tooltip, icon_action, icon_action_disabled, icon_action_spinning_with_tip,
    icon_action_with_tip, modal_dialog, progress_bar, progress_modal_dialog, radius_tier,
    section_header, section_title_with_icon, setting_row, shortcut_recorder_button,
    sliding_tab_strip_styled, status_badge, surface_color, text_color_role, text_field, textarea,
    toggle_switch, toolbar_separator,
};
pub(crate) use quota::quota_row;
pub(crate) use surface::{search_field_with_ref, tier_badge};
