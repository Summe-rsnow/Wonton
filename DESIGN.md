# Wonton — Design & Motion 2.0 Specification

A single-window desktop tool for Antigravity accounts: add accounts, read their
model quotas, and start Antigravity behind a process-scoped HTTP proxy.

> **Wonton `v1.10.0` Status (`NSH 0.12.0 · Bento v2.4.0 · Wonton v1.10.0`)**: Bento 2.x semantic roles, Motion 2.1 (`I`/`P`/`H`/`G`/`S`/`O`/`L`/`D`/`B`,
> reactive `bento::motion::is_reduced_motion()`), Desktop Keymap (`wonton.keymap.v1`),
> `SettingsDialog` rebind/conflict/reset UI, fixed-width `.tabular_nums()` quota slots,
> and §06 drag-reorder during live refresh are implemented and verified via
> `cargo check --all-targets`, `cargo tree -d` (0 duplicate `bento`/`nsh-*`), and `cargo test --locked` (50 passed + 1 ignored lib unit tests +
> 14 `tests/screen.rs` headless tests) + `App.test.tsx` (`nsh test`). Human Light/Dark screenshot matrix review is pending.

## 1. Product & Visual Direction

- **Primary task**: see which account still has quota, after adding accounts once.
- **Object**: an account (email), subscription tier, and its model pool quotas.
- **Always available**: add account, refresh, proxy target, start Antigravity (Classic / IDE / CLI), account filter (`Ctrl+F`), settings & keymap (`Ctrl+,`).
- **States**: no accounts, no search matches, loading quota, stale quota, refresh error, login expired, proxy invalid, Antigravity not found.
- **Targets**: desktop (Windows today; macOS/Linux share the design). No mobile target.
- **Visual rules (§02)**:
  - Minimal, quiet surfaces (`SurfaceRole::{Base, Inset, Raised, Overlay}`); hairline borders (`BorderRole::Subtle` / `Strong` / `Focus`); no heavy drop shadows except elevated dialogs and active dragged cards.
  - One accent (`primary`) for the single primary action per region; `destructive` only for removal/failures; `ValueTone::{Ok, Warn, Bad, Info, Neutral}` for semantic quota/status states (always glyph + text).
  - Corner radius derived from `theme().radius` (`R = 8pt` via `radius_tier`: `Sm = 0.75R` pills/grips, `Md = R` controls, `Lg = 1.5R` cards, `Xl = 2R` dialogs; `Full` pill reserved for switches, quota tracks, and status dots).
  - Density: desktop compact (`28–34pt` controls, `48pt` hidden title bar, `40pt` selection/filter bar, `720×560` minimum window).
  - Spacing: `4pt` scale (`4/8/12/16/24/32`); numeric percentages, counts, and timestamps use `.tabular_nums()` with fixed column widths (`w(px(38.0))` `.text_right()`, `w(px(74.0))` `.text_right()`, `min_w(px(52.0))` `.text_right()`).

### Semantic Tokens & Motion 2.0 Contract

- **Colors**: 100% semantic `theme()` / `bento::ui` role tokens from `theme.json` (`SurfaceRole`, `ControlRole`, `BorderRole`, `TextRole`, `ValueTone`). Zero raw `rgb(0x...)` or hex literals in `src/`.
- **Motion 2.0 Presets (§03)**:
  - `bento::motion::MotionToken` & reactive `is_reduced_motion()` / `effective_duration_for()` / `effective_scale()` (zero mount-time `reduce_motion()` snapshots, zero legacy `MOTION_*` constants):
    - `I` (`0ms`): focus ring, disabled/busy input lock, selection toggle, 1:1 drag pointer tracking
    - `P` (`80ms` / `120ms` settle, `PRESS_SCALE = 0.97`): standalone button/tab press feedback (cards/rows/inputs/titlebar window buttons do not scale)
    - `H` (`120ms` ease-out): hover border/wash, proxy disabled opacity fade, quota bar width tracking (`nsh_base::progress`)
    - `G` (`150ms`): status/tier badge color & glyph swaps in fixed slots (`上次使用`, `需重新登录`, `ULTRA`/`PRO`/`FREE`)
    - `S` (`180ms` ease-in-out): sliding tab indicator (`tab_group`), `toggle_switch` thumb, `VirtualDragReorder` sibling slot glide (`SELECTION_MS`)
    - `O` (`200ms` in / `140ms` out): modal dialogs, tooltips (`400ms` hover intent), bottom `notice_toast`
    - `L` (`220ms`): one-shot layout animation (`trigger_layout_animation`) on keyboard card reorder (`move_by_step`)
    - `D` (`1:1` tracking, `<=300ms` `drag_release_spring`): `VirtualDragReorder` card lift, drop settle, and cancel snap-back
    - `B` (`~1s` cycle): busy spinner (`icon_action_spinning_with_tip`, `action_busy`), taskbar progress (`set_window_progress`)
- **`is_reduced_motion()`**: all displacement, scale, spring, and looping spins collapse to `0ms` / `1.0` immediately (including runtime toggles via `set_simulated_reduce_motion`); progress/busy states remain readable via text, disabled/busy accessibility flags, and percentages.

## 2. UI Layer, Local Widgets & Direct NSH Call Audit

Audit of `Wonton/src/` against `BENTO_2_MOTION_PLAN.md` (§01, §04, §06):

### 2.1 Bento Shared Components & Shell (`bento::ui::*`, `bento::shell::*`, `bento::updater::*`, `bento::keymap::*`)

| Source | Symbols | §04 ID | Audit Tag | Notes |
|---|---|---|---|---|
| `src/ui/mod.rs` | `action`, `action_busy`, `action_disabled`, `action_sm`, `action_sm_disabled`, `ButtonKind` | A01 | `reuse` | Bento 2.0 unified `build_action` (28/34/40pt) |
| `src/ui/mod.rs` | `icon_action`, `icon_action_disabled`, `icon_action_spinning_with_tip`, `icon_action_with_tip`, `IconKind` | A02 | `reuse` | Refresh spin (`B`), danger/launch hierarchy (`I`/`H`) |
| `src/ui/mod.rs` | `hint_tooltip` | A04 | `reuse` | 400ms intent delay, reactive `is_reduced_motion()` |
| `src/ui/mod.rs` | `text_field`, `text_field_reactive`, `textarea` | B01 | `reuse` | 34pt fields + outer `focus_ring` |
| `src/ui/mod.rs` | `checkbox` | B04 | `reuse` | Select-all (indeterminate) & per-card selection |
| `src/ui/mod.rs` | `toggle_switch` | B06 | `reuse` | Proxy enabled & per-target launch-args toggles |
| `src/ui/mod.rs` | `hotkey_badge`, `mono_font` | C01 | `reuse` | Keymap chord keycap badges in `SettingsDialog` |
| `src/ui/mod.rs` | `progress_bar` | F01 | `reuse` | Batch import modal progress bar |
| `src/ui/mod.rs` | `setting_row`, `section_title_with_icon`, `close_behavior_selector` | G01 / G03 | `reuse` | `SettingsDialog` window behavior & keymap sections |
| `src/ui/mod.rs` | `card`, `section_header` | I01 / I02 | `reuse` | `1.5R` card container & `AccessibilityRole::Header` titles |
| `src/ui/mod.rs` | `divider`, `toolbar_separator` | I03 | `reuse` | Card quota divider & proxy/card toolbar separators |
| `src/ui/mod.rs` | `status_badge`, `ValueTone` | I04 | `reuse` | `上次使用` (`Info`), `需重新登录` (`Bad`) with glyph + text |
| `src/ui/mod.rs` | `empty_state_with_action` | I05 | `reuse` | Empty account list & empty search match CTA |
| `src/ui/mod.rs` | `modal_dialog`, `confirm_dialog` | I07 | `reuse` | `AddDialog`, `LaunchArgsDialog`, `SettingsDialog`, `confirm_delete_dialog` |
| `src/ui/mod.rs` | `progress_modal_dialog` | I08 | `reuse` | `import_progress_dialog` |
| `src/shell/mod.rs` | `NoticeCenter` (`notice_toast`) | I09 | `reuse` | Coalesced floating bottom toast (`O`) |
| `src/ui/icons.rs` | `bento::ui::icons::*` (`svg_icon`, `brand_mark_svg`, `CachedTrayIcon`) | J01 | `reuse` | Shared 24×24 stroke icons + cached tray icon |
| `src/ui/mod.rs`, `src/ui/quota.rs`, `src/ui/surface.rs` | `SurfaceRole`, `BorderRole`, `TextRole`, `RadiusTier`, `bento::motion::*` | §02/§03 | `migrated` | Migrated off `MOTION_*` & mount-time `reduce_motion()` snapshots |
| `src/lib.rs`, `src/shell/{mod,header}.rs`, `src/store/{keymap,state}.rs` | `desktop_window`, `title_bar_*`, `bind_desktop_keymap`, `toggle_window_fullscreen`, `tray`, `set_window_progress` | K01 / C02 | `reuse` | Window Model v2, tray, taskbar progress, `wonton.keymap.v1` |
| `src/shell/mod.rs` | `bento::updater::about_dialog` | I07 / A01 / A03 | `reuse` | Shared About & release update check dialog |

### 2.2 Wonton App-Local Widgets & Custom Views (`Wonton/src/`)

| Location | Local Widget / View | §04 ID | Audit Tag | M4 Status |
|---|---|---|---|---|
| `src/ui/surface.rs` | `tab_group`, `styled_tab` | A05 | `migrated` | Wraps `nsh_base::{tabs, tab}` (`role:tablist`/`role:tab`) with Bento A05 geometry (`SurfaceRole::Inset` track, `concentric_radius`, `S`/`P` motion, `focus_ring`) |
| `src/ui/surface.rs` | `search_field_with_ref` | B02 | `keep` | `ElementRef`-bound search field (`32pt`) with `SurfaceRole::Base`, `BorderRole::Focus`, fixed `26pt` clear slot |
| `src/ui/surface.rs` | `tier_badge` | I04 | `migrated` | `22pt` height & `0.75R` (`RadiusTier::Sm`) aligned with Bento I04, `ValueTone` + `Swap` |
| `src/ui/quota.rs` | `quota_row`, `quota_window_segment` | F01 / I04 | `migrated` | Uses `nsh_base::progress()`, `SurfaceRole::Inset`, `H` reactive duration, fixed `.tabular_nums()` widths (`38pt` %, `74pt` reset) |
| `src/ui/icons.rs` | `brand_mark`, `tray_icon_src` | J01 | `keep` | App-owned brand SVG (`assets/logo-mark.svg`) & tray PNG (`assets/tray-icon.png`) |
| `src/shell/account_card.rs` | `VirtualDragReorder`, `account_card`, `client_launch_buttons` | K02 / I01 / K03 | `migrated` | Adopts `drag_release_spring` (`D`), `SELECTION_MS` (`S`), `move_by_step` (`L` keyboard parity), `drag-origin-placeholder` & `drag-insertion-indicator`, reactive `is_reduced_motion()`, distinct hover/selected/`上次使用`/dragged surfaces. Retains global-`ids` slot index mapping instead of `bento::drag_list::DragList` so virtualized `list()` off-screen items never skew target indices |
| `src/shell/header.rs` | `header` | K01 | `reuse` | Composes `bento::shell::title_bar_*` + Settings icon button (`icons::SETTINGS`) |
| `src/shell/proxy_bar.rs` | `proxy_bar` | K01 / B01 / A02 | `migrated` | Bento 2.0 surface/border/text roles & `H` proxy opacity fade |
| `src/shell/mod.rs` | `Screen`, `accounts`, `selection_bar` | K01 / K03 | `migrated` | Single-screen workspace, `selection_bar` (`SurfaceRole::Inset` + filter), `list()` container, `bind_desktop_keymap` |
| `src/settings_dialog.rs` | `SettingsDialog` | I07 / C02 / G01 | `new` | Window close behavior + Keymap rebind/conflict/unbind/reset UI with recording isolation |
| `src/add_dialog.rs` | `AddDialog`, `tab_row`, `oauth_panel`, `token_panel`, `import_panel`, `notice_line` | I07 / A05 | `migrated` | Uses `crate::ui::{tab_group, styled_tab, section_header, text_color_role}` (zero direct `nsh_base` imports) |
| `src/launch_args_dialog.rs` | `LaunchArgsDialog`, `tab_row`, `target_panel` | I07 / A05 | `migrated` | Uses `crate::ui::{tab_group, styled_tab, section_header, text_color_role}` (zero direct `nsh_base` imports) |
| `src/dialogs.rs` | `confirm_delete_dialog`, `import_progress_dialog` | I07 / I08 | `migrated` | Uses `section_header`, `text_color_role`, `.tabular_nums()` |

### 2.3 Direct `nsh_base` / `nsh_core` UI Calls (`Wonton/src/`)

| Location | Call / Symbol | Audit Tag | Notes |
|---|---|---|---|
| `src/ui/surface.rs` | `nsh_base::{tabs, tab, input}` | `isolated` | Encapsulated in `src/ui/surface.rs` (`tab_group`, `styled_tab`, `search_field_with_ref`) |
| `src/ui/quota.rs` | `nsh_base::progress` | `isolated` | Encapsulated in `src/ui/quota.rs` (`quota_window_segment`) |
| `src/ui/surface.rs`, `src/shell/account_card.rs` | `nsh_base::theme` | `reuse` | Used only for `theme().radius` / `primary` / `accent` / `input` where `bento::ui` role wrapper isn't yet granular |
| `src/shell/mod.rs` | `nsh_core::prelude::list` | `reuse` | Virtualized account list keyed by `store::filtered_account_ids` |
| `src/shell/account_card.rs`, dialogs | `nsh_core::prelude::{view, text, when, each, animated_value}` | `reuse` | Core layout/reactive/motion primitives; zero raw `reduce_motion()` snapshots |
| `src/shell/mod.rs` | `nsh_core::element::desktop::{current_window, quit, set_tray, tray, MenuItem}` | `keep` | Native OS tray & menu integration |
| `src/store/actions.rs` | `nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog}` | `n/a` | Native OS file picker (non-rendered) |

---

## 3. Component Ledger (`Wonton`)

| 组件 ID | 导出名 / 本地符号 | 使用页 | 变体 | 状态 | 负责人 | 证据 | 结论 |
|---|---|---|---|---|---|---|---|
| A01 | `bento::ui::{action, action_busy, action_disabled, action_sm, action_sm_disabled}` | `AddDialog`, `LaunchArgsDialog`, `SettingsDialog`, `dialogs`, `about_dialog` | `Primary` / `Secondary` / `Ghost` / `Destructive`, `sm`, busy, disabled | 默认 / 悬停 / 按压 / 焦点 / 禁用 / 忙碌 | `wonton-m4` | `tests/screen.rs` (14 tests) + `cargo check` | 已通过（行为）；待人工截图 |
| A02 | `bento::ui::{icon_action, icon_action_disabled, icon_action_spinning_with_tip, icon_action_with_tip}` | `header`, `proxy_bar`, `selection_bar`, `account_card` | `Primary` / `Secondary` / `Subtle` / `Danger` / `ToolbarDanger` / `Launch` / `ToolbarLaunch` | 默认 / 悬停 / 按压 / 焦点 / 禁用 / 刷新旋转 | `wonton-m4` | `shows_version_and_updated_toolbar_controls` | 已通过（行为）；待人工截图 |
| A04 | `bento::ui::hint_tooltip` | `proxy_bar`, `account_card`, `header` | 单行 / 动态状态文案 | 悬停 400ms / 键盘焦点 / 禁用不冲突 | `wonton-m4` | Bento M3 `gallery_headless` + `account_card` | 已通过（行为）；待人工截图 |
| A05 | `tab_group` + `styled_tab` (`src/ui/surface.rs`) | `AddDialog`, `LaunchArgsDialog` | 3 项分段切换 (`网页授权`/`手动 Token`/`本机导入`, `经典版`/`IDE`/`CLI`) | 默认 / 悬停 / 选中滑块 / 焦点 / 减弱 | `wonton-m4` | `the_add_dialog_opens_on_oauth_without_enterprise_and_closes`, `launch_args_dialog_*` | 已通过（行为）；待人工截图 |
| B01 | `bento::ui::{text_field, text_field_reactive, textarea}` | `proxy_bar`, `AddDialog`, `LaunchArgsDialog`, `SettingsDialog` | 单行 (`select_text_on_focus`), 多行 | 默认 / 悬停 / 焦点环 / 只读禁用态 / 错误态 | `wonton-m4` | `desktop_keymap_ime_modal_isolation_conflict_and_reset`, `launch_args_dialog_*` | 已通过（行为）；待人工截图 |
| B02 | `search_field_with_ref` (`src/ui/surface.rs`) | `selection_bar` | 带 `ElementRef` 聚焦与固定 `26pt` 清空槽 | 默认 / 悬停 / 焦点 / IME 组合 / 清空 | `wonton-m4` | `desktop_keymap_ime_modal_isolation_conflict_and_reset` | 已通过（行为）；待人工截图 |
| B04 | `bento::ui::checkbox` | `selection_bar`, `account_card`, `confirm_close_dialog` | 全选半选态 / 单项勾选 / 带文案 | 未选 / 半选 / 已选 / 悬停 / 焦点 | `wonton-m4` | `selecting_accounts_updates_refresh_button_and_allows_batch_delete` | 已通过（行为）；待人工截图 |
| B06 | `bento::ui::toggle_switch` | `proxy_bar`, `LaunchArgsDialog`, `title_bar_autostart_toggle` | 开关（带标签/无标签） | 关 / 开 / 悬停 / 焦点 | `wonton-m4` | `theme_modes_and_proxy_toggle_work`, `autostart_toggle_*` | 已通过（行为）；待人工截图 |
| C01/C02 | `hotkey_badge` + `SettingsDialog` (`settings_keymap_section`) + `store/keymap.rs` | `SettingsDialog`, `Screen` | 5 项桌面命令 (`Global` / `Page("main")`) | 展示 / 改绑录入 / 冲突提示 / `F11` 拒绝 / 解绑 / 重置 | `wonton-m4` | `wonton_keymap_registry_*`, `desktop_keymap_ime_modal_isolation_conflict_and_reset` | 已通过（行为）；待人工截图 |
| F01 | `bento::ui::progress_bar` + `quota_window_segment` | `import_progress_dialog`, `account_card` | 模态导入进度条；`5H` / `周` 额度池行 | 0–100% / 数值变化 / 减弱静态 / `Ok`/`Warn`/`Bad` | `wonton-m4` | `drag_during_live_refresh_cancel_drop_reorder_and_fixed_quota_widths` (列宽断言) | 已通过（行为）；待人工截图 |
| G01/G03 | `setting_row`, `section_title_with_icon`, `close_behavior_selector` | `SettingsDialog` | 窗口行为 + 快捷键配置 | 静止 / 单选 `S` | `wonton-m4` | `desktop_keymap_ime_modal_isolation_conflict_and_reset` | 已通过（行为）；待人工截图 |
| I01 | `bento::ui::card` + `account_card` | `accounts` (`list()`) | 普通卡片 / `上次使用` 边框 / 选中态 / 拖拽抬起 (`Overlay`) | 默认 / 悬停 / 选中 / `上次使用` / 拖拽中 | `wonton-m4` | `drag_during_live_refresh_*`, `last_used_badge_*` | 已通过（行为）；待人工截图 |
| I03 | `bento::ui::{divider, toolbar_separator}` | `account_card`, `proxy_bar` | 卡片内分割线 / 工具栏竖线 | 静止 | `wonton-m4` | `shows_version_and_updated_toolbar_controls` | 已通过（行为）；待人工截图 |
| I04 | `bento::ui::status_badge` + `tier_badge` | `account_card` | `Info` (`上次使用`), `Bad` (`需重新登录`), `tier_badge` (`ULTRA`/`PRO`/`FREE`) | 语义色 + 图形/文字 / `Swap` | `wonton-m4` | `last_used_badge_*`, `drag_during_live_refresh_*` | 已通过（行为）；待人工截图 |
| I05 | `bento::ui::empty_state_with_action` | `accounts` (0 账号 / 0 匹配时) | 空账号引导 / 空筛选引导 + 主操作 CTA | 静止 | `wonton-m4` | `start()`, `exporting_without_accounts_shows_a_notice` | 已通过（行为）；待人工截图 |
| I07 | `bento::ui::{modal_dialog, confirm_dialog}` + `about_dialog` + `confirm_close_dialog` | `AddDialog`, `LaunchArgsDialog`, `SettingsDialog`, `dialogs`, `Screen` | 520 / 540 / 560 / 380pt 弹窗及共享弹窗 | 遮罩入退 / Esc / 点击外部 / 焦点归还 / 减弱 | `wonton-m4` | `the_add_dialog_*`, `the_about_dialog_*`, `desktop_keymap_*`, `runtime_reduce_motion_*` | 已通过（行为）；待人工截图 |
| I08 | `bento::ui::progress_modal_dialog` | `import_progress_dialog` | 420pt 不可提前关闭进度弹窗 | 导入中 / 完成卸载 | `wonton-m4` | `cargo check` | 待导入端到端截图 |
| I09 | `bento::shell::NoticeCenter` (`notice_toast`) | `Screen` 底部浮层 | `Ok` / `Bad` / `Info` | 入退 / 合并 / 弹窗开启时抑制 | `wonton-m4` | `saving_the_proxy_says_so`, `exporting_without_accounts_shows_a_notice` | 已通过（行为）；待人工截图 |
| J01 | `bento::ui::icons::*` + `brand_mark` + `tray_icon_src` | 全局工具栏、卡片、标题栏、托盘 | 14–16pt 矢量图标 + `logo-mark.svg` + `tray-icon.png` | 静止 / 刷新旋转 | `wonton-m4` | `shows_version_and_updated_toolbar_controls` | 已通过（行为）；待人工截图 |
| K01 | `bento::shell::{desktop_window, title_bar_*, remember_window_placement, tray}` | `lib.rs`, `header.rs`, `shell/mod.rs` | 720×560 最小窗、48pt 隐藏标题栏、系统托盘、任务栏进度 | 正常 / 静默启动 / 关闭到托盘 / 二次唤醒 / 全屏 | `wonton-m4` | `shell::tests::*`, `normal_vs_silent_startup_*`, `desktop_keymap_*` | 已通过（行为）；待人工截图 |
| K02 | `VirtualDragReorder` (`src/shell/account_card.rs`) | `accounts` (`list()`) | 卡片与抓手垂直拖拽 + 键盘 `↑/↓` 重排 | 拖拽跟手 (`I`) / 插入线与原位占位 / 释放阻尼 (`D`) / 更新中取消 / 键盘 `L` | `wonton-m4` | `drag_during_live_refresh_cancel_drop_reorder_and_fixed_quota_widths` | 已通过（行为）；待人工截图 |
| K03 | `nsh_core::prelude::list` + `selection_bar` | `accounts` (`src/shell/mod.rs`) | 虚拟化列表（稳定 `filtered_account_ids` key，行内零局部 Signal） | 增删 / 排序 / 筛选 / 刷新 / 回收不串态 | `wonton-m4` | `selecting_accounts_*`, `drag_during_live_refresh_*` | 已通过（行为）；待人工截图 |

---

## 4. Per-Screen Motion Inventory

> Automated behavioral & runtime `is_reduced_motion()` checks pass across `tests/screen.rs` (`14/14`) and `lib` unit tests (`50/50`). Light/dark visual inspection remains marked `待人工截图`.

### 4.1 主窗口与标题栏 (`Screen` + `header`, `src/lib.rs`, `src/shell/{mod,header}.rs`)

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 (`is_reduced_motion()` / 连续操作) | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| 窗口冷启动 / 静默启动 (`--silent`) / 单实例唤醒 / 全屏 (`Alt+Enter`) | 启动或二次激活 → 恢复记忆尺寸位置 (`720×560` 起) 并聚焦主窗；`Alt+Enter` 切换全屏 | `I` | 无入场位移；隐藏/切主题不重播动画 | `Alt+Enter` (`window.fullscreen`) 可切全屏，拒绝 `F11` | `已通过 (Headless + Core)` |
| 标题栏开机自启开关 / 设置按钮 / 关于按钮 / 主题 3 态切换 | 点击或空格 → 切换主题 (`跟随系统`/`浅色`/`深色`)、自启或打开设置/关于弹窗 | `S` / `H` / `P` | 主题颜色 `I` 立即切换，禁用全屏色变动画；窗口系统键不缩放 | Tab 可达、`focus_visible` 外环清晰；`Ctrl+,` 打开设置 | `已通过 (Headless)` |

### 4.2 代理与全局工具栏 & 选择筛选栏 (`proxy_bar` + `selection_bar`, `src/shell/{proxy_bar,mod}.rs`)

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| HTTP 代理开关与 Host/Port 编辑 | 切换开关或聚焦输入框 → Host/Port 区透明度平滑变化 (`1.0`↔`0.45`)，聚焦全选 | `S` (开关) / `H` (透明度 120ms) / `I` (焦点) | `is_reduced_motion()` 下开关滑块与透明度即时到位；快速连续切换以最后目标为准 | `toggle_switch` + `text_field` 支持 Tab/Enter，`focus_visible` 独立外环 | `已通过 (Headless)` |
| 测速 / 刷新 (`Ctrl+R`) / 导入导出 / 启动客户端图标按钮 | 点击或 `Ctrl+R` → 测速/刷新图标旋转并标记 `busy`；任务栏同步进度 | `H` / `P` / `G` / `B` | `is_reduced_motion()` 下停止旋转，保留 `"正在测试代理…"` / `"正在刷新…"` 文案与 `busy` 状态 | 全按钮具备 `accessibility_label` 与 `hint_tooltip` (`400ms`) | `已通过 (Headless)` |
| 选择汇总与账号筛选栏 (`selection_bar`) | `Ctrl+F` 聚焦筛选框 (`When::Auto` IME 保护) 输入过滤；选中 ≥1 项 → 计数切换并显隐取消按钮；`Alt+←`/`Esc` 清除 | `I` / `G` | `SurfaceRole::Inset` 底面 + `.tabular_nums()` 计数 + 固定 `26pt` 清空槽，不引起列表跳动 | `Ctrl+F` 聚焦并全选，`Alt+←` 在弹窗外清除筛选/选择 | `已通过 (Headless)` |

### 4.3 账号卡片列表、拖拽排序与额度行 (`accounts` + `account_card` + `VirtualDragReorder` + `quota_row`)

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| **§06 验收场景：更新中拖动 → 取消 → 排序** | 账号卡片刷新（quota/错误更新）期间拖动 → 卡片抬起 (`SurfaceRole::Overlay`, `z_index 20`, `BorderRole::Focus`, `shadow_lg`) 跟手移动，原位显示 `drag-origin-placeholder`，跨中点兄弟卡让位并显示 `drag-insertion-indicator`；`Esc`/中断取消时 `drag_release_spring` 回原位，松手后 `drag_release_spring` 吸附并持久化新序 | `D` (跟手 `I`，兄弟 `S` `180ms`，释放弹簧 `<=300ms`) / `L` (键盘上下移动) | `is_reduced_motion()` 下关闭 `S`/`D`/`L` 位移过渡直接落位；节点回收 (`unregister`) 自动取消活动拖拽，不串行、不越界 | 抓手为可聚焦 `role:button[拖动排序]`，`focus_visible` 外环清晰，聚焦后 `↑`/`↓` (`on_key_with`) 等价上下重排 | `已通过 (Headless)` |
| **§06 验收场景：额度数值变化与状态徽标更新** | 刷新返回新额度 (`90%` → `8%`)、`上次使用` 标记切换或刷新失败 → `5H`/`周` `nsh_base::progress` 条宽平滑追踪、切换徽标与错误图标提示 | `H` (条宽 `120ms`) / `G` (徽标与错误提示 `150ms`) | 固定 `w(px(38.0))` 百分比与 `w(px(74.0))` 倒计时宽度 + `.tabular_nums()` + `.text_right()`，**数值变化不改变卡宽与行宽**；`is_reduced_motion()` 下即时到位 | 状态同时含图形+中文标签 (`上次使用` / `需重新登录` / 警告图标+`刷新失败：…`) | `已通过 (Headless)` |
| `list()` 虚拟化增删、筛选与回收 | 添加/删除/筛选/批量刷新账号 → 按稳定 `filtered_account_ids` key 更新行投影，零 per-row `Signal` | `I` (无逐行入出场延迟) | 增删/筛选后不重播其余行动画，勾选、刷新旋转与 `上次使用` 不因单元回收串态 | 卡片内抓手、复选框、启动、导出、刷新、删除按钮独立响应 | `已通过 (Headless)` |

### 4.4 添加账号弹窗 (`AddDialog`, `src/add_dialog.rs`)

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| 打开与关闭弹窗 (`modal_dialog(520.0)`) | 点击 `+` 或空态 CTA → 遮罩淡入 + 内容入场；关闭/遮罩/Esc → 卸载并归还焦点 | `O` (入 200 / 出 140ms) | `is_reduced_motion()` 直接显示/卸载；关闭后不残留拦截层 | Esc 关闭并恢复焦点；Tab 仅在弹窗内循环 | `已通过 (Headless)` |
| 3 分段标签切换 (`tab_group` + `styled_tab`) | 点击或方向键切换标签 → 指示器滑向目标项，面板内容切换 | `S` (`Tabs` 弹簧/`180ms`) / `P` (`0.97`) | 快速跨项点击直接重定向；`is_reduced_motion()` 无滑行 | `role:tablist` / `role:tab` 方向键可切换，`focus_visible` 环可见 | `已通过 (Headless)` |
| OAuth / 手动添加 / JSON 导入 / 本机读取异步提交 | 点击主按钮 → 按钮切为 `action_busy`，结果写入底部 `notice_line` | `G` / `B` | 忙碌期间抑制重复触发；任务栏同步进度并在完成/关闭时清理 | 按钮保持禁用+忙碌可读状态 | `已通过 (Headless)` |

### 4.5 启动参数设置弹窗 (`LaunchArgsDialog`, `src/launch_args_dialog.rs`)

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| 打开/关闭与 3 客户端标签切换 (`经典版` / `IDE` / `CLI (agy)`) | 点击工具栏滑块图标 → 弹窗打开；校验失败自动切回出错客户端标签 | `O` / `S` / `G` | `is_reduced_motion()` 瞬时落位；取消或关闭不持久化草稿 | Esc 关闭；Tab 遍历开关、快捷按钮、多行输入框、恢复默认/取消/保存 | `已通过 (Headless)` |
| 开关、`+ --remote-debugging-port=0` 与实时校验 | 切换开关或编辑参数 → 底部 `.tabular_nums()` 统计实时更新参数个数或报错 | `S` (开关) / `G` (状态提示) | 连续输入以最新文本校验为准，无布局跳动 (`min_h(px(18.0))`) | `textarea` 支持中文/引号路径输入，Esc 退出 | `已通过 (Headless)` |

### 4.6 应用设置与快捷键弹窗 (`SettingsDialog`, `src/settings_dialog.rs`)

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| 打开/关闭 (`Ctrl+,` / 标题栏设置按钮) 与窗口关闭行为选择 | 点击设置图标或 `Ctrl+,` → 打开 560pt 设置弹窗，切换关闭策略即时持久化 | `O` (弹窗) / `S` (`close_behavior_selector`) | `is_reduced_motion()` 直接显隐与切换；弹窗开启期间隔离底层 `Alt+←` / `Ctrl+F` | Esc 关闭弹窗；录制时 `Esc` 优先取消录制而不关弹窗 | `已通过 (Headless)` |
| 快捷键改绑、系统保留键拦截、冲突替换、解绑与重置 | 点击 `改绑` → 进入录入隔离态；输入无效/`F11` 显示错误；输入已有快捷键显示 `ValueTone::Warn` 冲突栏与 `替换冲突`；应用/重置持久化至 `wonton.keymap.v1` | `I` (录入隔离) / `G` (冲突提示与徽标更新) | 关闭或卸载弹窗 (`cleanup`) 自动清除录制状态；保留 `wonton.state.v1` 兼容 | 录入框 `Enter` 提交、`Esc` 取消并同步关闭编辑行 | `已通过 (Headless)` |

### 4.7 删除确认、批量导入进度、关于更新、关闭询问、浮动通知与托盘

| 场景 / 交互 | 触发 → 终态 | Motion 2.0 预设 | 减弱与中断 | 键盘与焦点路径 | 结论 |
|---|---|---|---|---|---|
| 删除确认弹窗 (`confirm_delete_dialog`, `src/dialogs.rs`) | 点击垃圾桶 → 380pt 危险确认框；取消不改数据，确认移除选中账号 | `O` | `is_reduced_motion()` 无位移；明确声明删除对象与数量 | Esc 取消并归还焦点 | `已通过 (Headless)` |
| 批量导入进度弹窗 (`import_progress_dialog`, `src/dialogs.rs`) | 导入多账号 JSON → 420pt 进度窗与 `.tabular_nums()` 计数器更新，完成后卸载 | `O` / `H` / `I` | 内部状态变更不重播入场；`is_reduced_motion()` 进度条即时跳变 | 数字 `.tabular_nums()` 防抖动 | `待人工端到端截图` |
| 关于与检查更新 (`about_dialog`) / 关闭询问 (`confirm_close_dialog`) | 对应触发 → 弹出共享弹窗并执行检查或关闭策略 | `O` / `G` + `B` | `is_reduced_motion()` 无位移 | Esc 关闭/取消；全键盘可达 | `已通过 (Headless)` |
| 底部浮动通知 (`NoticeCenter`) 与系统托盘 (`set_tray`) | 提示出现/自动消失；托盘点击或菜单唤醒主窗/刷新 | `O` (通知) / `I` (原生托盘) | 弹窗开启时抑制底层通知；`computed` 隔离托盘重建 | 通知带语义角色文字与 `LiveRegion::Polite` | `已通过 (Headless + Core)` |

---

## 5. Layout Reference (`src/`)

- **Window Shell**: `bento::shell::desktop_window` (`id = "main"`, hidden title bar `48pt`, min `720×560`, `close_on_press = false`, `singleInstance: true` reopen focus, `--silent` tray startup, `remember_window_placement`).
- **Header (`src/shell/header.rs`)**: `title_bar_shell` with `title_bar_brand`, subtitle `"Antigravity 账号与额度"`, `title_bar_autostart_toggle`, `title_bar_right_with_theme` (About/Update button + Settings button + 3-mode theme switcher).
- **Proxy & Action Toolbar (`src/shell/proxy_bar.rs`)**: wrap-capable row (`SurfaceRole::Base`, `BorderRole::Subtle` bottom hairline) with HTTP proxy toggle, Host/Port (`select_text_on_focus(true)`, Enter-to-save, `ValueTone::Warn` `"未保存"` badge when dirty; valid drafts auto-commit before launch/switch/refresh/add/import), proxy test/save on left; import, export, refresh, delete, add-account | launch-args, Classic, IDE, CLI icon buttons on right.
- **Selection, Filter & Account List (`src/shell/mod.rs`, `account_card.rs`, `ui/quota.rs`)**: `40pt` `SurfaceRole::Inset` `selection_bar` (checkbox, `.tabular_nums()` status summary, `196pt` `search_field_with_ref`, clear button) above the sole scroller `list(store::filtered_account_count, ...)` keyed by `store::filtered_account_ids`; each `account_card` has focusable drag grip (`↑`/`↓` + pointer drag), selection checkbox, email, `tier_badge`, `上次使用` / `需重新登录` `status_badge`, `.tabular_nums()` relative age, Classic/IDE/CLI/export/refresh/delete icon actions, and 1–3 compact `quota_row`s (`Gemini` → `Claude / GPT` → `Gemini Argon`).
