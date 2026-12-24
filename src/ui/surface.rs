//! Wonton-specific surface widgets (`tier_badge`, `tab_group`, `styled_tab`)
//! built on Bento 2.0 semantic roles and Motion 2.0 presets.

use bento::motion::{MotionToken, PRESS_SCALE, effective_duration_for, effective_scale};
use bento::ui::{
    BorderRole, IconKind, RadiusTier, SurfaceRole, TextRole, ValueTone, border_color,
    concentric_radius, focus_ring, icon_action_with_tip, icons, radius_tier, surface_color,
    text_color_role,
};
use nsh_base::{TabsElement, input, tab, tabs, theme};
use nsh_core::prelude::*;

/// A compact pill naming an account's subscription tier (`ULTRA`, `PRO`, `FREE`)
/// aligned with Bento I04 height (`22pt`) and `0.75R` (`RadiusTier::Sm`).
pub(crate) fn tier_badge(
    tier: impl Fn() -> crate::google::AccountTier + Copy + 'static,
) -> impl IntoElement {
    use crate::google::AccountTier;
    let label = move || SharedString::from(tier().label());
    let fg = move || match tier() {
        AccountTier::Ultra => theme().primary,
        AccountTier::Pro => ValueTone::Warn.foreground_color(),
        AccountTier::Free => ValueTone::Neutral.foreground_color(),
    };
    let bg = move || match tier() {
        AccountTier::Ultra => theme().primary.opacity(0.16),
        AccountTier::Pro => ValueTone::Warn.surface_color(),
        AccountTier::Free => ValueTone::Neutral.surface_color(),
    };
    view()
        .flex_shrink_0()
        .px_2()
        .h(px(22.0))
        .items_center()
        .justify_center()
        .rounded(move || radius_tier(RadiusTier::Sm))
        .bg(bg)
        .transition_colors()
        .duration(move || effective_duration_for(MotionToken::Swap))
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg),
        )
}

/// Segmented tab track (`A05` / `SurfaceRole::Inset`) with sliding `SurfaceRole::Base`
/// indicator and native `Tabs` roving keyboard semantics (`role:tablist`).
pub(crate) fn tab_group(accessibility_label: &'static str) -> TabsElement {
    tabs()
        .accessibility_label(accessibility_label)
        .flex_row()
        .self_start()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(move || radius_tier(RadiusTier::Md))
        .border_1()
        .border_color(move || border_color(BorderRole::Subtle))
        .bg(move || surface_color(SurfaceRole::Inset))
        .indicator_style(|s| {
            s.top(px(2.0))
                .bottom(px(2.0))
                .rounded(move || px(concentric_radius(theme().radius.0, 2.0)))
                .bg(move || surface_color(SurfaceRole::Base))
        })
}

/// A themed tab segment inside [`tab_group`] preserving `role:tab`, Motion 2.0 `S`/`P`
/// feedback, reactive `is_reduced_motion()`, and keyboard `focus_visible` ring.
pub(crate) fn styled_tab(
    label: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    tab()
        .selected(selected)
        .accessibility_label(label)
        .on_press(move |_: &()| on_press())
        .focus_visible(focus_ring)
        .h(px(26.0))
        .px(px(10.0))
        .items_center()
        .justify_center()
        .rounded(move || px(concentric_radius(theme().radius.0, 2.0)))
        .hover(move |s| {
            s.style_when(
                move || !selected(),
                |s| s.bg(move || theme().secondary.opacity(0.75)),
            )
        })
        .active(|s| s.scale(move || effective_scale(PRESS_SCALE)))
        .transition()
        .ease_in_out()
        .duration(move || effective_duration_for(MotionToken::Selection))
        .child(text(label).text_xs().style_with(move |s| {
            if selected() {
                s.font_weight(FontWeight::MEDIUM)
                    .text_color(move || text_color_role(TextRole::Primary))
            } else {
                s.text_color(move || text_color_role(TextRole::Secondary))
            }
        }))
}

/// Compact search input (`34pt` height) that binds `input_ref` directly to the underlying
/// `nsh_base::input` so `search.focus` (`Ctrl+F`) can focus and select text cleanly.
pub(crate) fn search_field_with_ref(
    value: impl Fn() -> String + Copy + 'static,
    placeholder: impl IntoReactive<String>,
    accessibility_label: impl IntoReactive<SharedString>,
    input_ref: ElementRef,
    on_change: impl Fn(&str) + 'static,
    on_clear: impl Fn() + 'static,
) -> impl IntoElement {
    let on_clear = std::rc::Rc::new(on_clear);
    view()
        .h(px(32.0))
        .pl(px(10.0))
        .pr(px(4.0))
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(move || radius_tier(RadiusTier::Md))
        .border_1()
        .border_color(move || theme().input)
        .bg(move || surface_color(SurfaceRole::Base))
        .hover(|s| s.border_color(move || border_color(BorderRole::Focus).opacity(0.65)))
        .focus_within(|s| s.border_color(move || border_color(BorderRole::Focus)))
        .transition_colors()
        .duration(move || effective_duration_for(MotionToken::Hover))
        .child(icons::svg_icon(icons::SEARCH, 14.0, move || {
            text_color_role(TextRole::Secondary)
        }))
        .child(
            input()
                .element_ref(&input_ref)
                .value(value)
                .on_change(on_change)
                .auto_correct(false)
                .placeholder(placeholder)
                .app_class("placeholder:text-muted-foreground")
                .label(accessibility_label)
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .text_xs()
                .text_color(move || text_color_role(TextRole::Primary)),
        )
        .child(
            view()
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .child(when(
                    move || !value().is_empty(),
                    move || {
                        let on_clear = std::rc::Rc::clone(&on_clear);
                        icon_action_with_tip(
                            IconKind::Subtle,
                            icons::CLOSE,
                            "清空筛选",
                            "清空筛选",
                            || false,
                            move || on_clear(),
                        )
                    },
                )),
        )
}
