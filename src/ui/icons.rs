//! Wonton-specific brand mark and tray icon, plus re-exports of shared Bento stroke icons.

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

pub(crate) use bento::ui::icons::{
    svg_icon, ACTIVITY, ALERT_TRIANGLE, CLOSE, CODE_IDE, DOWNLOAD, GRIP, KEYBOARD, LAYERS, PLUS,
    REFRESH, ROCKET, SAVE, SEARCH, SETTINGS, SLIDERS, TERMINAL, TRASH, UPLOAD,
};

pub(crate) const BRAND_MARK: &str = include_str!("../../assets/logo-mark.svg");
const TRAY_ICON_PNG: &[u8] = include_bytes!("../../assets/tray-icon.png");

static TRAY_ICON: bento::ui::CachedTrayIcon = bento::ui::CachedTrayIcon::new(TRAY_ICON_PNG);

/// Renders the full-color Wonton brand mark in its authored gradients.
pub(crate) fn brand_mark(size: f32) -> impl IntoElement {
    bento::ui::icons::brand_mark_svg(BRAND_MARK, size)
}

/// Returns the cached full-color 64x64 data URI for the system tray icon.
pub(crate) fn tray_icon_src() -> ImageSrc {
    TRAY_ICON.get()
}
