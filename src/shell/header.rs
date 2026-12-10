//! Hidden-title-bar window header built on `bento::shell::title_bar_shell`.

use bento::shell::{
    about_icon_button, title_bar_autostart_toggle, title_bar_brand, title_bar_right_with_theme,
    title_bar_shell,
};
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::store;

pub(super) fn header(about_dialog_open: Signal<bool>) -> impl IntoElement {
    title_bar_shell(
        48.0,
        title_bar_brand(crate::APP_META),
        text("Antigravity 账号与额度")
            .min_w(px(0.0))
            .flex_shrink(1.0)
            .text_xs()
            .number_of_lines(1)
            .text_color(move || theme().muted_foreground),
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .child(title_bar_autostart_toggle())
            .child(title_bar_right_with_theme(
                about_icon_button(
                    crate::APP_META,
                    move || store::available_update().map(|u| u.version),
                    move || {
                        store::clear_notice();
                        about_dialog_open.set(true);
                    },
                ),
                store::theme_mode,
                store::set_theme_mode,
            )),
    )
}
