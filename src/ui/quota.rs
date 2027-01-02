//! One quota pool on a single horizontal row (`5H` and `周` side by side, or `周` only for Argon / Free).
//! Uses fixed-width `.tabular_nums()` numeric slots so live quota updates never resize cards.

use bento::motion::{MotionToken, effective_duration_for};
use bento::ui::{SurfaceRole, TextRole, ValueTone, surface_color, text_color_role};
use nsh_base::progress;
use nsh_core::prelude::*;

use crate::format;
use crate::google::ModelQuota;

/// Renders one quota group (`Gemini`, `Gemini Argon`, `Claude`, `Claude / GPT`) with
/// its 5H and/or weekly window bars aligned on one compact row.
pub(crate) fn quota_row(
    model: impl Fn() -> ModelQuota + Copy + 'static,
    now_ms: impl Fn() -> i64 + Copy + 'static,
) -> impl IntoElement {
    let show_5h = move || !model().is_weekly_only;
    let show_weekly = move || {
        let m = model();
        m.is_weekly_only || m.weekly_remaining.is_some()
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .h(px(22.0))
        .child(
            text(move || SharedString::from(model().name))
                .w(px(126.0))
                .flex_shrink_0()
                .number_of_lines(1)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || text_color_role(TextRole::Primary)),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_3()
                .child(when(show_5h, move || {
                    quota_window_segment(
                        "5H",
                        move || model().remaining,
                        move || model().reset.unwrap_or_default(),
                        now_ms,
                    )
                }))
                .child(when(show_weekly, move || {
                    quota_window_segment(
                        "周",
                        move || {
                            let m = model();
                            m.weekly_remaining.unwrap_or(m.remaining)
                        },
                        move || {
                            let m = model();
                            if m.is_weekly_only {
                                m.weekly_reset.or(m.reset).unwrap_or_default()
                            } else {
                                m.weekly_reset.unwrap_or_default()
                            }
                        },
                        now_ms,
                    )
                }))
                .child(when(
                    move || !show_weekly(),
                    || view().flex_1().min_w(px(0.0)),
                )),
        )
}

fn quota_window_segment(
    window_label: &'static str,
    remaining: impl Fn() -> f32 + Copy + 'static,
    reset: impl Fn() -> String + Copy + 'static,
    now_ms: impl Fn() -> i64 + Copy + 'static,
) -> impl IntoElement {
    let tone = move || ValueTone::of(remaining());
    let percentage = move || format::percent(remaining());
    let reset_text = move || {
        let text = reset();
        format::reset_label(
            Some(text.as_str()).filter(|text| !text.is_empty()),
            now_ms(),
        )
    };
    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text(window_label)
                .w(px(18.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(move || text_color_role(TextRole::Secondary)),
        )
        .child(
            progress()
                .value(move || remaining().clamp(0.0, 1.0) * 100.0)
                .accessibility_label(window_label)
                .flex_1()
                .min_w(px(36.0))
                .track_style(|s| {
                    s.w_full()
                        .h(px(5.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(move || surface_color(SurfaceRole::Inset))
                })
                .indicator_style(move |s| {
                    s.h_full()
                        .rounded_full()
                        .bg(move || tone().color())
                        .transition_all()
                        .ease_out()
                        .duration(move || effective_duration_for(MotionToken::Hover))
                }),
        )
        .child(
            text(move || format!("{}%", percentage()))
                .w(px(38.0))
                .flex_shrink_0()
                .text_right()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(move || tone().color()),
        )
        .child(
            text(reset_text)
                .w(px(74.0))
                .flex_shrink_0()
                .text_right()
                .text_xs()
                .tabular_nums()
                .number_of_lines(1)
                .text_color(move || text_color_role(TextRole::Secondary)),
        )
}
