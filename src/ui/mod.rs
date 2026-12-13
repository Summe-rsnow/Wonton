//! Wonton's UI layer: re-exports the shared Bento design system and adds
//! Wonton-specific account quota bars, subscription tier badges, and icons.

pub(crate) mod icons;
mod quota;
mod surface;

pub(crate) use bento::ui::{
    action, action_busy, action_disabled, action_sm, action_sm_disabled, border_color, card,
    checkbox, close_behavior_selector, confirm_dialog, divider, empty_state_with_action,
    focus_ring, hint_tooltip, hotkey_badge, icon_action, icon_action_disabled,
    icon_action_spinning_with_tip, icon_action_with_tip, modal_dialog, mono_font, progress_bar,
    progress_modal_dialog, radius_tier, section_header, section_title_with_icon, setting_row,
    status_badge, surface_color, text_color_role, text_field, text_field_reactive, textarea,
    toggle_switch, toolbar_separator, BorderRole, ButtonKind, IconKind, RadiusTier, SurfaceRole,
    TextRole, ValueTone,
};
pub(crate) use quota::quota_row;
pub(crate) use surface::{search_field_with_ref, styled_tab, tab_group, tier_badge};
