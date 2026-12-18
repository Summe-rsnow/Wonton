//! Desktop Keymap registry, persistence (`wonton.keymap.v1`), and recording isolation.

use bento::keymap::{
    DesktopKeymap, KeymapAction, KeymapRegistry, KeymapScope, PersistedKeymap, actions,
};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;

use super::state::{Tone, set_notice};

const KEYMAP_STORAGE_KEY: &str = "wonton.keymap.v1";

/// Builds Wonton's canonical desktop command registry (`NO F11`, `Alt+Enter` fullscreen).
pub fn build_wonton_keymap_registry() -> KeymapRegistry {
    let mut reg = KeymapRegistry::with_desktop_defaults();
    reg.register_action(KeymapAction::new(
        actions::APP_SETTINGS,
        KeymapScope::Global,
        "打开设置",
        "Open Settings",
        Some("mod+,"),
    ));
    reg.register_action(KeymapAction::new(
        actions::SEARCH_FOCUS,
        KeymapScope::Page("main".to_owned()),
        "聚焦账号筛选",
        "Focus Account Filter",
        Some("mod+f"),
    ));
    reg.register_action(KeymapAction::new(
        actions::APP_REFRESH,
        KeymapScope::Global,
        "刷新账号额度",
        "Refresh Accounts",
        Some("mod+r"),
    ));
    reg.register_action(KeymapAction::new(
        actions::NAVIGATION_BACK,
        KeymapScope::Global,
        "清除筛选或取消选择",
        "Clear Filter / Selection",
        Some("alt+left"),
    ));
    reg.register_action(KeymapAction::new(
        actions::WINDOW_FULLSCREEN,
        KeymapScope::Global,
        "切换全屏",
        "Toggle Fullscreen",
        Some("alt+enter"),
    ));
    reg
}

#[derive(Clone, Copy)]
struct DesktopKeymapSlot(DesktopKeymap);

impl Default for DesktopKeymapSlot {
    fn default() -> Self {
        Self(DesktopKeymap::new(build_wonton_keymap_registry()))
    }
}

/// Returns the surface-global [`DesktopKeymap`] controller for Wonton.
pub(crate) fn desktop_keymap() -> DesktopKeymap {
    global::<DesktopKeymapSlot>().with_untracked(|slot| slot.0)
}

pub(super) fn load_persisted_keymap() {
    let Some(raw) = Storage::get_item(KEYMAP_STORAGE_KEY) else {
        return;
    };
    match PersistedKeymap::from_json_str(&raw) {
        Ok(persisted) => desktop_keymap().apply_persisted(&persisted),
        Err(err) => log::warn!("解析 Wonton 快捷键配置失败：{err}"),
    }
}

fn persist_keymap() {
    match desktop_keymap().to_persisted().to_json_string() {
        Ok(json) => {
            if let Err(err) = Storage::set_item(KEYMAP_STORAGE_KEY, json) {
                log::warn!("保存 Wonton 快捷键配置失败：{err}");
            }
        }
        Err(err) => log::warn!("序列化 Wonton 快捷键配置失败：{err}"),
    }
}

/// Persists current desktop keymap overrides to local storage.
pub(crate) fn persist_desktop_keymap() {
    persist_keymap();
}

/// Returns the active platform-formatted shortcut label for `action_id` (reactively tracked).
pub(crate) fn desktop_keymap_label(action_id: &str) -> Option<String> {
    desktop_keymap().display_label(action_id)
}

/// Restores all desktop shortcuts to defaults and persists.
pub(crate) fn reset_all_desktop_shortcuts() {
    desktop_keymap().reset_all();
    persist_keymap();
    set_notice("已恢复全部应用内快捷键默认设置", Tone::Info);
}

/// Marks whether a shortcut-recording input is active (suspends bound commands while recording).
pub(crate) fn set_keymap_recording(recording: bool) {
    desktop_keymap().set_recording(recording);
}

pub(crate) fn is_keymap_recording() -> bool {
    desktop_keymap().is_recording()
}
