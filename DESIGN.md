# Wonton — design standards

A single-window desktop tool for Antigravity accounts: add accounts, read their
model quotas, and start Antigravity behind a proxy the app sets.

## Product

- Primary task: see which account still has quota, after adding accounts once.
- Object: an account (email) and its model quotas.
- Always available: add account, refresh, proxy target, start Antigravity.
- States: no accounts, loading quota, stale quota, refresh error, login expired,
  proxy invalid, Antigravity not found.
- Targets: desktop (Windows today; macOS/Linux share the design). No mobile target.

## Visual language

- Minimal, quiet surfaces; hairline borders; no shadows except on the dialog.
- One accent (`primary`) for the one committal action of a region; `destructive`
  only for removal and failures; `success`/`warning` only for quota states.
- Radius: `theme().radius` everywhere (8pt); no pills except the status dot.
- Type: platform UI font, `text-sm` body, `text-xs` metadata, `text-base` titles.
- Spacing: the 4pt scale only (`gap_1` … `gap_6`, `p_4`).
- Density: desktop compact — controls 32pt, rows 28–40pt.

### Tokens

All colors come from the Gemini-inspired light/dark theme (`theme.json`):
`background`, `foreground`, `card`, `muted`, `muted-foreground`, `accent`,
`accent-foreground`, `secondary`, `border`, `primary`, `primary-foreground`,
`destructive`, `destructive-foreground`, plus `success`, `warning`, and `scrim`
(a scrim carries its own alpha, so modal backdrops remain theme tokens too).

### Motion tokens

| Token | Value | For |
|---|---|---|
| instant | 120ms | hover wash, color change |
| fast | 180ms | press |
| base | 240ms | selection, glyph swap |

Press: scale 0.97 (`transition_transform`, 150ms, soft settle).
Hover: `accent` wash, `transition_colors`, 120ms.
Reduced motion: every motion below lands instantly (`reduce_motion()` is honored by
`Motion` and by `transition_*`).

## Motion inventory

| Change | Motion |
|---|---|
| Button pressed (add, refresh, start, save) | scale 0.97, `fast`, soft settle |
| Button hover | `accent` wash, `instant`, ease-out |
| Add-account dialog opens | `FadeInUp`-equivalent: rise 8pt and fade, `slow` (360ms), ease-out |
| Add-account dialog closes | none (native dismissal), content unmounted |
| Launch-args dialog opens | `FadeInUp`-equivalent: rise 8pt and fade, `slow` (360ms), ease-out |
| Launch-args dialog closes | none (native dismissal), content unmounted |
| Dialog tab changes | one sliding indicator (native `tabs()` indicator), `base`, ease-in-out |
| Quota bar value updates | width transition `base`, ease-in-out (`reduce_motion()` sets duration to `0ms`) |
| Account row appears after add | rise 8pt and fade in, `slow` |
| Account last-used marker updates | `上次使用` info pill (`ValueTone::Info`) mounts on the newly launched account and its card border shifts to `theme().primary.opacity(0.45)` |
| Account row removed | none (unmounted); the list closes the gap instantly |
| About dialog opens | `FadeInUp` (`motion().entering(MotionPreset::FadeInUp)`), `slow`, ease-out |
| About dialog closes | none (native dismissal), content unmounted |
| Update check state changes | button disables with `busy` accessibility state (`action_busy`) and `"正在检测…"`, status text updates in place |
| OAuth / token / local import async action | primary/secondary button uses `action_busy` (announces busy + disables while running); taskbar progress updates via `set_window_progress` and clears on completion |
| Tooltip appears / dismisses | fade + subtle scale (`0.95 -> 1.0`), `instant` (120ms), skipped when `reduce_motion()` is set |
| Tab content switch (网页授权 / 手动 Token / 本机导入, 经典版 / IDE / CLI) | instant swap; the panels are small and adjacent |
| Notice text appears (saved / started / error) | floating bottom toast, fade in `instant`, auto-dismisses after 3s (6s for errors) |
| Quota refreshing | toolbar/row refresh icon spins with `busy` accessibility state (`icon_action_spinning_with_tip`); batch refresh drives taskbar progress (`Indeterminate` -> `Normal` -> cleared) |
| Account selection checkbox toggled | fill & border color transition, `instant`, ease-out |
| Batch import modal opens | `FadeInUp`-equivalent: rise 8pt and fade, `slow` (360ms), ease-out |
| Batch import progress bar updates | width transition `base`, ease-in-out; mirrors progress to Windows taskbar via `set_window_progress` and clears on completion |
| Account card drag reorder | dragged card lifts above siblings (`z_index` 20, `shadow_lg`, `primary` border) and tracks pointer 1:1 via `AnimatedValue`; sibling cards glide smoothly (`140ms` ease-out, skipped when `reduce_motion()` is set) into vacated slots as midpoints cross; dropped card settles (`140ms` ease-out) and persists |
| Reduced motion | all of the above instant; nothing depends on motion to be understood |

## The `ui` layer

`src/ui/`: `icons` (24×24 stroke vector SVG icon definitions plus `assets/logo-mark.svg` and `assets/tray-icon.png`), `button` (`ButtonKind`
primary / secondary / ghost / destructive, `IconKind` primary / secondary / toolbar_danger / toolbar_launch / launch /
subtle / danger, `action_busy`, `external_link`, `hint_tooltip`, `icon_action`, `icon_action_disabled`,
`icon_action_spinning_with_tip`, `icon_action_with_tip`, and `segmented_icon`),
`input` (text field and textarea with `select_text_on_focus(true)` on proxy host/port and manual token inputs, checkbox, shared vertically centered `toggle_switch`, and `radio_option`), `surface` (card, divider,
empty state, status badge, tier badge, notice toast), `quota` (single-row pool bar
with inline `5H` and `周` windows; `Argon` and Free show `周` only), and
`progress_bar`. The dialog's tabs use `nsh_base`'s `tabs` with the app's
indicator style. Features compose these and never style a control themselves.

## Layout

One workspace wrapped in NSH 0.8.0 Window Model v2 `bento::shell::desktop_window` (`id = "main"`, hidden title bar, min bounds 720×560, `close_on_press = false`, automatic `on_reopen` restore/focus, and silent startup in tray via `--silent` when launched at login): an immersive window header integrated into the hidden system title bar via `bento::shell::title_bar_shell` (`48pt`, draggable via `window_drag`, reserving `title_bar().left`/`right` for native window controls; brand mark `assets/logo-mark.svg` + title + version badge `vX.Y.Z` + subtitle + autostart toggle + right-hand controls via `bento::shell::title_bar_right_with_theme`: About/Update icon button | 3-mode icon appearance switcher `跟随系统`/`浅色模式`/`深色模式` on the far right), a compact HTTP proxy & action toolbar (enable/disable toggle switch, host, port with `select_text_on_focus(true)`, test proxy, save proxy grouped on the left; non-text icon buttons on the right ordered as import, export [selected or all], refresh [selected or all], delete [selected, disabled when none selected], add-account | launch-args settings, launch Classic, launch IDE, launch CLI), a fixed-height (`34pt`) selection summary bar, then the virtualized, reorderable compact account list (`virtual_list` with zero per-row local signals; each row with a vector drag grip, selection checkbox, subscription tier badge `ULTRA` / `PRO` / `FREE`, an optional `上次使用` info pill (with subtle `theme().primary.opacity(0.45)` card border emphasis) on the most recently launched/switched account, the three quota pools ordered `Gemini` → `Claude 5.5 / GPT` → `Gemini Argon` (`周` only at bottom, when eligible) showing `5H` and `周` side by side on one row with concise durations like `4小时38分` / `6天23小时`, and non-text vector icon actions for Classic / IDE / CLI client launch, export, refresh, and delete — which opens a two-step confirmation dialog — all with hover tooltips and `accessibility_label`s), which is the page's main region and the only scroller. Desktop system tray (`assets/tray-icon.png` cached via `bento::ui::CachedTrayIcon`) restores, shows, and focuses via `bento::shell::restore_and_focus_window` on click/menu and exposes show, refresh-all, about, autostart toggle, close-button preference (`每次询问` / `最小化到托盘` / `直接退出应用`), and quit; pressing close with `每次询问` opens the close modal with a `不再提示` checkbox. Notices float at the bottom via `notice_toast` without shifting layout. Minimum window 720×560; window size and position are remembered via `bento::shell::remember_window_placement` across restarts, tray hides, and exits; the toolbar wraps cleanly on narrower viewports.
