//! The screen's flows, with the steps a user takes: version badge, toolbar
//! layout, add-account dialog (without Enterprise/GCP), about & update dialog,
//! proxy settings, theme modes, and close behavior.

use std::time::Duration;

use nsh_core::platform::{Idiom, Os};
use nsh_core::prelude::{point, px, size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{DragOptions, Headless, MemoryStorage};

const GONE: Duration = Duration::from_secs(5);

fn start() -> Headless {
    let mut config = EngineConfig::new(Root::of::<nsh_app_wonton::TestApp>());
    config.viewport = size(px(860.0), px(640.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("还没有账号").unwrap();
    app
}

#[test]
fn shows_version_and_updated_toolbar_controls() {
    let app = start();
    assert!(app.screen().shows(concat!("v", env!("CARGO_PKG_VERSION"))));
    for label in [
        "关于",
        "测试",
        "保存",
        "导入",
        "导出",
        "全部刷新",
        "删除",
        "添加账号…",
        "启动参数",
        "启动反重力",
        "启动 Antigravity IDE",
        "启动 Antigravity CLI",
    ] {
        assert!(
            app.screen().matches(&format!("role:button[{label}]")).unwrap(),
            "missing toolbar button: {label}"
        );
    }

    assert!(
        app.screen().matches("role:switch[开机自启]").unwrap(),
        "missing autostart toggle switch in header"
    );

    // Verify title bar order: About icon button sits to the left of the theme switcher.
    let layout = app.screen().layout_nodes();
    let about_id = app.screen().id("role:button[关于]").unwrap();
    let theme_id = app.screen().id("role:button[跟随系统]").unwrap();
    let about_x = layout
        .iter()
        .find(|n| n.id == about_id)
        .map(|n| n.bounds.origin.x.0)
        .expect("about button layout bounds");
    let theme_x = layout
        .iter()
        .find(|n| n.id == theme_id)
        .map(|n| n.bounds.origin.x.0)
        .expect("theme switcher layout bounds");
    assert!(
        about_x < theme_x,
        "expected About button ({about_x}) to be left of theme switcher ({theme_x})"
    );
}

#[test]
fn the_add_dialog_opens_on_oauth_without_enterprise_and_closes() {
    let mut app = start();
    app.press("role:button[添加账号…]").unwrap();
    app.wait_for("网页授权").unwrap();
    assert!(!app.screen().shows("使用企业版（GCP）客户端"));
    assert!(!app.screen().matches("role:button[导入账号 JSON]").unwrap());
    app.press("role:tab[手动 Token]").unwrap();
    app.wait_for_gone("打开授权页面", GONE).unwrap();
    assert!(app.screen().matches("role:button[导入账号 JSON]").unwrap());
    app.press("role:tab[本机导入]").unwrap();
    app.wait_for("从本机导入").unwrap();
    assert!(!app.screen().matches("role:button[导入账号 JSON]").unwrap());
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("网页授权", GONE).unwrap();
    assert!(app.screen().shows("还没有账号"));
}

#[test]
fn the_about_dialog_shows_version_links_and_update_check() {
    let mut app = start();
    app.press("role:button[关于]").unwrap();
    app.wait_for("版本更新").unwrap();
    assert!(app.screen().shows(concat!("v", env!("CARGO_PKG_VERSION"))));
    assert!(app.screen().shows("Apache-2.0"));
    assert!(app.screen().matches("role:button[检测更新]").unwrap());
    assert!(app.screen().matches("role:link[Summe-rsnow/Wonton]").unwrap());
    assert!(app
        .screen()
        .matches("role:link[打开发布页 (GitHub Releases)]")
        .unwrap());
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("版本更新", GONE).unwrap();
}

#[test]
fn saving_the_proxy_says_so() {
    let mut app = start();
    app.press("role:button[保存]").unwrap();
    app.wait_for("代理已保存").unwrap();
    app.press("role:button[关闭提示]").unwrap();
    app.wait_for_gone("代理已保存", GONE).unwrap();
}

#[test]
fn exporting_without_accounts_shows_a_notice() {
    let mut app = start();
    assert!(app.screen().matches("role:button[导入]").unwrap());
    app.press("role:button[导出]").unwrap();
    app.wait_for("没有可导出的账号").unwrap();
}

#[test]
fn theme_modes_and_proxy_toggle_work() {
    let mut app = start();
    app.press("role:button[深色模式]").unwrap();
    app.press("role:button[浅色模式]").unwrap();
    app.press("role:button[跟随系统]").unwrap();

    app.press("role:switch[启用 HTTP 代理]").unwrap();
    app.wait_for("已关闭 HTTP 代理（将使用直连）").unwrap();
    app.press("role:switch[启用 HTTP 代理]").unwrap();
    app.wait_for("已启用 HTTP 代理").unwrap();
}

#[test]
fn close_prompt_can_cancel_and_minimize_to_tray_without_asking_again() {
    let mut app = start();

    // First close press shows confirmation prompt; Cancel leaves window open.
    app.press_window_close("main").unwrap();
    app.wait_for("关闭 Wonton").unwrap();
    app.press("role:radio[退出应用]").unwrap();
    app.press("role:button[取消]").unwrap();
    app.wait_for_gone("关闭 Wonton", GONE).unwrap();
    assert!(app.window_state("main").unwrap().is_some_and(|s| s.visible));

    // Second close press: pick Tray + "不再提示", confirm -> hides main window.
    app.press_window_close("main").unwrap();
    app.wait_for("关闭 Wonton").unwrap();
    app.press("role:radio[最小化到系统托盘]").unwrap();
    app.press("role:checkbox[不再提示]").unwrap();
    app.press("role:button[确定]").unwrap();
    app.wait_for_gone("关闭 Wonton", GONE).unwrap();
    assert!(app.window_state("main").unwrap().is_some_and(|s| !s.visible));

    // Subsequent close presses honor the saved preference without re-opening the prompt.
    app.press_window_close("main").unwrap();
    assert!(!app.screen().shows("关闭 Wonton"));
}

#[test]
fn last_used_badge_renders_on_persisted_account_and_clears_on_delete() {
    let entry = nsh_app_wonton::seed_storage_entry_with_last_used_for_test(
        &[("a@b.c", "Ultra"), ("d@e.f", "Pro")],
        Some("d@e.f"),
    );

    let mut config = EngineConfig::new(Root::of::<nsh_app_wonton::TestApp>());
    config.viewport = size(px(860.0), px(640.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([entry]));
    let mut app = Headless::start(config).unwrap();

    app.wait_for("a@b.c").unwrap();
    app.wait_for("d@e.f").unwrap();
    app.wait_for("上次使用").unwrap();
    assert_eq!(app.screen().count("text:上次使用").unwrap(), 1);

    // Confirm the badge renders on the second account's row ("d@e.f"), below "a@b.c".
    let layout = app.screen().layout_nodes();
    let y_of = |selector: &str| -> f32 {
        let id = app.screen().id(selector).unwrap();
        layout
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.bounds.origin.y.0)
            .unwrap()
    };
    let first_y = y_of("text:a@b.c");
    let second_y = y_of("text:d@e.f");
    let badge_y = y_of("text:上次使用");
    assert!(
        badge_y > first_y && (badge_y - second_y).abs() < 20.0,
        "expected 上次使用 (y={badge_y}) on d@e.f row (y={second_y}) below a@b.c (y={first_y})"
    );

    // Delete "d@e.f" -> "上次使用" disappears while "a@b.c" stays.
    app.press("role:checkbox[选择 d@e.f]").unwrap();
    app.press("role:button[删除]").unwrap();
    app.wait_for("确认删除账号").unwrap();
    app.press("role:button[确认删除]").unwrap();
    app.wait_for_gone("确认删除账号", GONE).unwrap();
    app.wait_for_gone("上次使用", GONE).unwrap();

    assert!(!app.screen().shows("d@e.f"));
    assert!(!app.screen().shows("上次使用"));
    assert!(app.screen().shows("a@b.c"));
}

#[test]
fn autostart_toggle_updates_state_in_test_mode_without_os_mutation() {
    let mut app = start();
    assert!(app.screen().matches("role:switch[开机自启]").unwrap());

    app.press("role:switch[开机自启]").unwrap();
    app.wait_for("已开启开机自启").unwrap();

    app.press("role:switch[开机自启]").unwrap();
    app.wait_for("已关闭开机自启").unwrap();
}

#[test]
fn launch_args_dialog_shows_default_remote_debugging_and_supports_per_target_edits() {
    let mut app = start();

    app.press("role:button[启动参数]").unwrap();
    app.wait_for("启动参数设置").unwrap();
    app.wait_for("已启用，启动 Antigravity 时将附加 1 个参数").unwrap();

    // IDE defaults to enabled with --remote-debugging-port=0.
    app.press("role:tab[IDE]").unwrap();
    app.wait_for("已启用，启动 Antigravity IDE 时将附加 1 个参数").unwrap();

    // CLI defaults to disabled/empty, and can be configured independently.
    app.press("role:tab[CLI (agy)]").unwrap();
    app.wait_for("已关闭，启动 Antigravity CLI 时不附加自定义参数").unwrap();

    app.press("role:button[+ --remote-debugging-port=0]").unwrap();
    app.wait_for("已启用，启动 Antigravity CLI 时将附加 1 个参数").unwrap();

    app.press("role:button[保存设置]").unwrap();
    app.wait_for_gone("启动参数设置", GONE).unwrap();
    app.wait_for("启动参数已保存").unwrap();

    // Reopen to confirm the CLI edit persisted, then restore defaults and save.
    app.press("role:button[启动参数]").unwrap();
    app.wait_for("启动参数设置").unwrap();
    app.press("role:tab[CLI (agy)]").unwrap();
    app.wait_for("已启用，启动 Antigravity CLI 时将附加 1 个参数").unwrap();

    app.press("role:button[恢复默认]").unwrap();
    app.wait_for("已关闭，启动 Antigravity CLI 时不附加自定义参数").unwrap();

    app.press("role:button[保存设置]").unwrap();
    app.wait_for_gone("启动参数设置", GONE).unwrap();
    app.wait_for("启动参数已保存").unwrap();
}

#[test]
fn normal_vs_silent_startup_hides_until_reopen_and_initializes_proxy_and_accounts() {
    // 1. Normal launch opens the main window visible.
    let mut normal_app = start();
    assert!(
        normal_app.window_state("main").unwrap().is_some_and(|s| s.visible),
        "normal startup should show the main window"
    );
    drop(normal_app);

    // 2. Silent autostart launch starts hidden in tray without popping up a window,
    // while still loading persisted accounts & proxy config, and restores on singleInstance reopen.
    let entry = nsh_app_wonton::seed_storage_entry_with_proxy_for_test(
        &[("silent@wonton.test", "Ultra")],
        true,
        "127.0.0.1",
        17890,
        None,
    );
    let mut config = EngineConfig::new(Root::of::<nsh_app_wonton::SilentTestApp>());
    config.viewport = size(px(860.0), px(640.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([entry]));

    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    let silent_state = app
        .window_state("main")
        .unwrap()
        .expect("main window should exist after first render");
    assert!(
        !silent_state.visible,
        "silent startup must keep main window hidden"
    );
    assert!(
        !app.screen().shows("silent@wonton.test"),
        "hidden silent window must not expose visible UI before restore"
    );

    // singleInstance reopen restores and shows the hidden window with persisted accounts & proxy ready.
    app.reopen().unwrap();
    assert!(
        app.window_state("main").unwrap().is_some_and(|s| s.visible),
        "main window should become visible after singleInstance reopen"
    );
    app.wait_for("silent@wonton.test").unwrap();

    // Proxy configuration initialized cleanly during silent launch and reacts normally.
    assert!(app.screen().matches("role:switch[启用 HTTP 代理]").unwrap());
    app.press("role:button[保存]").unwrap();
    app.wait_for("代理已保存").unwrap();
}

#[test]
fn drag_during_live_refresh_cancel_drop_reorder_and_fixed_quota_widths() {
    let entry = nsh_app_wonton::seed_storage_entry_with_last_used_for_test(
        &[
            ("alpha@wonton.test", "Ultra"),
            ("beta@wonton.test", "Pro"),
            ("gamma@wonton.test", "Free"),
        ],
        Some("beta@wonton.test"),
    );

    let mut config = EngineConfig::new(Root::of::<nsh_app_wonton::M4HarnessApp>());
    config.viewport = size(px(860.0), px(640.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([entry]));
    let mut app = Headless::start(config).unwrap();

    app.wait_for("alpha@wonton.test").unwrap();
    app.wait_for("beta@wonton.test").unwrap();
    app.wait_for("gamma@wonton.test").unwrap();
    app.wait_for("90%").unwrap();

    let y_of = |app: &mut Headless, selector: &str| -> f32 {
        let layout = app.screen().layout_nodes();
        let id = app.screen().id(selector).unwrap();
        layout
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.bounds.origin.y.0)
            .unwrap()
    };
    let width_of = |app: &mut Headless, selector: &str| -> f32 {
        let layout = app.screen().layout_nodes();
        let id = app.screen().id(selector).unwrap();
        layout
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.bounds.size.width.0)
            .unwrap()
    };

    let y_alpha_init = y_of(&mut app, "text:alpha@wonton.test");
    let y_beta_init = y_of(&mut app, "text:beta@wonton.test");
    let y_gamma_init = y_of(&mut app, "text:gamma@wonton.test");
    assert!(y_alpha_init < y_beta_init && y_beta_init < y_gamma_init);

    // Record numeric slot and card widths before live quota updates.
    let pct_width_before = width_of(&mut app, "text:90% >> nth=0");
    let beta_email_x_before = {
        let layout = app.screen().layout_nodes();
        let id = app.screen().id("text:beta@wonton.test").unwrap();
        layout.iter().find(|n| n.id == id).unwrap().bounds.origin.x.0
    };

    // 1. Start dragging first card downward past second card, then trigger live quota refresh WHILE HELD.
    app.drag_and_hold(
        "role:button[拖动排序] >> nth=0",
        point(px(0.0), px(150.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_for("id:drag-origin-placeholder").unwrap();
    app.wait_for("id:drag-insertion-indicator").unwrap();

    // Live quota update arrives mid-drag (90% -> 8%, 95% -> 63%).
    app.press_key("ctrl+alt+1").unwrap();
    app.wait_for("8%").unwrap();
    app.wait_for("63%").unwrap();

    // Drag state, origin placeholder, and insertion indicator remain intact across live refresh!
    assert!(app.screen().matches("id:drag-origin-placeholder").unwrap());
    assert!(app.screen().matches("id:drag-insertion-indicator").unwrap());

    // Fixed-width numeric quota slots never resize when digits change (90% -> 8%).
    let pct_width_after = width_of(&mut app, "text:8% >> nth=0");
    assert!(
        (pct_width_before - pct_width_after).abs() < 0.5,
        "quota percentage slot width changed: before={pct_width_before}, after={pct_width_after}"
    );

    // 2. Cancel active drag via Escape -> cards snap back cleanly without reordering.
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:drag-origin-placeholder", GONE).unwrap();
    app.wait_for_gone("id:drag-insertion-indicator", GONE).unwrap();
    assert!(
        y_of(&mut app, "text:alpha@wonton.test") < y_of(&mut app, "text:beta@wonton.test"),
        "cancel must preserve original order"
    );

    // 3. Drag first card again while a live error banner arrives on gamma, then drop to reorder.
    app.drag_and_hold(
        "role:button[拖动排序] >> nth=0",
        point(px(0.0), px(150.0)),
        DragOptions::default(),
    )
    .unwrap();
    app.wait_for("id:drag-insertion-indicator").unwrap();
    app.press_key("ctrl+alt+2").unwrap();
    app.wait_for("刷新失败：网络超时").unwrap();
    assert!(app.screen().matches("id:drag-insertion-indicator").unwrap());

    app.drop_held().unwrap();
    app.wait_for_gone("id:drag-insertion-indicator", GONE).unwrap();
    app.idle(Duration::from_millis(350)).unwrap();

    let y_beta_reordered = y_of(&mut app, "text:beta@wonton.test");
    let y_alpha_reordered = y_of(&mut app, "text:alpha@wonton.test");
    let y_gamma_reordered = y_of(&mut app, "text:gamma@wonton.test");
    assert!(
        y_beta_reordered < y_alpha_reordered && y_alpha_reordered < y_gamma_reordered,
        "expected beta ({y_beta_reordered}) < alpha ({y_alpha_reordered}) < gamma ({y_gamma_reordered}) after drop"
    );

    // Zero cross-card state corruption: 上次使用 stays on beta, error stays on gamma.
    let badge_y = y_of(&mut app, "text:上次使用");
    assert!(
        (badge_y - y_beta_reordered).abs() < 20.0,
        "上次使用 must remain on beta@wonton.test after reorder"
    );
    let beta_email_x_after = {
        let layout = app.screen().layout_nodes();
        let id = app.screen().id("text:beta@wonton.test").unwrap();
        layout.iter().find(|n| n.id == id).unwrap().bounds.origin.x.0
    };
    assert!((beta_email_x_before - beta_email_x_after).abs() < 0.5);

    // 4. Keyboard move parity: focus first grip (`beta`) and press ArrowDown.
    app.press("role:button[拖动排序] >> nth=0").unwrap();
    app.press_key("down").unwrap();
    app.idle(Duration::from_millis(250)).unwrap();
    let y_alpha_kb = y_of(&mut app, "text:alpha@wonton.test");
    let y_beta_kb = y_of(&mut app, "text:beta@wonton.test");
    assert!(
        y_alpha_kb < y_beta_kb,
        "expected keyboard ArrowDown on first grip to swap beta below alpha: alpha={y_alpha_kb}, beta={y_beta_kb}"
    );
}

#[test]
fn desktop_keymap_ime_modal_isolation_conflict_and_reset() {
    let entry = nsh_app_wonton::seed_storage_entry_with_last_used_for_test(
        &[("alpha@wonton.test", "Ultra"), ("beta@wonton.test", "Pro")],
        Some("alpha@wonton.test"),
    );

    let mut config = EngineConfig::new(Root::of::<nsh_app_wonton::TestApp>());
    config.viewport = size(px(860.0), px(640.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([entry]));
    let mut app = Headless::start(config).unwrap();

    app.wait_for("alpha@wonton.test").unwrap();
    app.wait_for("beta@wonton.test").unwrap();

    // 1. `Mod+F` (`search.focus`) focuses the account filter input.
    app.clear_commands();
    app.press_key("mod+f").unwrap();
    let search_id = app.screen().id("label:筛选账号").unwrap();
    assert!(
        app.screen()
            .commands()
            .iter()
            .any(|(id, cmd)| *id == search_id && matches!(cmd, nsh_core::Command::Focus)),
        "expected Mod+F to focus account search input"
    );

    // 2. IME composition protection (`When::Auto`): compose + type_text is not hijacked.
    app.compose("label:筛选账号", "账号").unwrap();
    app.type_text("label:筛选账号", "beta").unwrap();
    assert_eq!(app.screen().input_text("label:筛选账号").unwrap(), Some("beta"));
    app.wait_for("匹配 1/2 个").unwrap();
    assert!(!app.screen().shows("alpha@wonton.test"));

    // 3. `Alt+Enter` (`window.fullscreen`, non-F11) emits FullScreen request without panicking.
    app.press("role:checkbox[选择 beta@wonton.test]").unwrap();
    app.clear_commands();
    app.press_key("alt+enter").unwrap();
    assert!(
        app.screen().commands().iter().any(|(_, cmd)| matches!(
            cmd,
            nsh_core::Command::Desktop(d)
                if matches!(
                    d.as_ref(),
                    nsh_core::desktop::DesktopCommand::Request(
                        nsh_core::desktop::WindowRequest::SetMode(
                            nsh_core::desktop::WindowMode::FullScreen
                        )
                    )
                )
        )),
        "expected Alt+Enter to request WindowMode::FullScreen"
    );

    // 4. `Mod+,` opens Settings; modal isolates `Alt+Left` so filter stays intact while modal open.
    app.press_key("mod+,").unwrap();
    app.wait_for("应用设置").unwrap();
    app.wait_for("应用内快捷键 (Keymap)").unwrap();
    app.press_key("alt+left").unwrap();
    assert!(app.screen().shows("应用设置"));
    assert!(!app.screen().shows("alpha@wonton.test"));
    assert!(app.screen().shows("已选 1/2 个（导出 / 刷新 / 删除仅含所选）"));

    // 5. Escape while recording cancels recording without closing Settings.
    app.press("id:keymap-row-search.focus >> 改绑").unwrap();
    app.wait_for("label:输入 聚焦账号筛选 快捷键").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("label:输入 聚焦账号筛选 快捷键", GONE).unwrap();
    assert!(app.screen().shows("应用设置"));

    // 6. Reject reserved `F11`, report conflict on `ctrl+,`, then rebind cleanly to `ctrl+shift+k`.
    app.press("id:keymap-row-search.focus >> 改绑").unwrap();
    app.clear("label:输入 聚焦账号筛选 快捷键").unwrap();
    app.type_text("label:输入 聚焦账号筛选 快捷键", "f11").unwrap();
    app.press("id:keymap-row-search.focus >> 应用").unwrap();
    app.wait_for("无效或系统保留快捷键：reserved OS shortcut `f11` (it toggles full screen)")
        .unwrap();

    app.clear("label:输入 聚焦账号筛选 快捷键").unwrap();
    app.type_text("label:输入 聚焦账号筛选 快捷键", "ctrl+,").unwrap();
    app.press("id:keymap-row-search.focus >> 应用").unwrap();
    app.wait_for("替换冲突").unwrap();

    app.clear("label:输入 聚焦账号筛选 快捷键").unwrap();
    app.type_text("label:输入 聚焦账号筛选 快捷键", "ctrl+shift+k").unwrap();
    app.press("id:keymap-row-search.focus >> 应用").unwrap();
    app.wait_for_gone("label:输入 聚焦账号筛选 快捷键", GONE).unwrap();
    assert!(app.screen().shows("Ctrl+Shift+K"));

    // Close Settings -> rebound `ctrl+shift+k` focuses search, `alt+left` clears search filter.
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("应用设置", GONE).unwrap();
    app.press("role:checkbox[选择 beta@wonton.test]").unwrap();
    app.clear_commands();
    app.press_key("ctrl+shift+k").unwrap();
    assert!(
        app.screen()
            .commands()
            .iter()
            .any(|(id, cmd)| *id == search_id && matches!(cmd, nsh_core::Command::Focus)),
        "expected rebound Ctrl+Shift+K to focus account search input"
    );

    app.press("role:checkbox[选择 beta@wonton.test]").unwrap();
    app.press_key("alt+left").unwrap();
    app.wait_for("alpha@wonton.test").unwrap();

    // Reset all bindings back to defaults.
    app.press_key("mod+,").unwrap();
    app.wait_for("应用设置").unwrap();
    app.press("role:button[恢复全部默认]").unwrap();
    app.wait_for("Ctrl+F").unwrap();
    app.press("role:button[关闭]").unwrap();
    app.wait_for_gone("应用设置", GONE).unwrap();
}

#[test]
fn runtime_reduce_motion_theme_and_long_copy_stress() {
    let long_email = "very.long.developer.account.name.for.wonton.m4.overflow.verification@enterprise.example.com";
    let entry = nsh_app_wonton::seed_storage_entry_with_last_used_for_test(
        &[(long_email, "Ultra"), ("beta@wonton.test", "Pro")],
        Some(long_email),
    );

    let mut config = EngineConfig::new(Root::of::<nsh_app_wonton::M4HarnessApp>());
    config.viewport = size(px(760.0), px(600.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([entry]));
    let mut app = Headless::start(config).unwrap();

    app.wait_for(long_email).unwrap();
    app.wait_for("90%").unwrap();

    // Verify long email truncates cleanly without pushing trailing action buttons or percentages off-viewport.
    let layout = app.screen().layout_nodes();
    let bounds_of = |selector: &str| {
        let id = app.screen().id(selector).unwrap();
        layout
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.bounds)
            .unwrap()
    };
    let email_bounds = bounds_of(&format!("text:{long_email}"));
    let badge_bounds = bounds_of("text:上次使用");
    let pct_bounds = bounds_of("text:90% >> nth=0");
    assert!(
        email_bounds.origin.x.0 + email_bounds.size.width.0 <= badge_bounds.origin.x.0 + 1.0,
        "long email ({:?}) must not overlap 上次使用 badge ({:?})",
        email_bounds,
        badge_bounds
    );
    assert!(
        pct_bounds.origin.x.0 + pct_bounds.size.width.0 <= 760.0,
        "quota percentage readout clipped past viewport: {:?}",
        pct_bounds
    );

    // Toggle runtime reduce_motion ON (`ctrl+alt+3`), switch Dark mode, open/close Settings, update quota.
    app.press_key("ctrl+alt+3").unwrap();
    app.press("role:button[深色模式]").unwrap();
    app.press_key("mod+,").unwrap();
    app.wait_for("应用设置").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("应用设置", GONE).unwrap();

    app.press_key("ctrl+alt+1").unwrap();
    app.wait_for("63%").unwrap();

    // Toggle runtime reduce_motion back OFF and restore Light mode.
    app.press_key("ctrl+alt+3").unwrap();
    app.press("role:button[浅色模式]").unwrap();
    assert!(app.screen().shows(long_email));
}
