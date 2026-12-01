//! The screen's flows, with the steps a user takes: version badge, toolbar
//! layout, add-account dialog (without Enterprise/GCP), about & update dialog,
//! proxy settings, theme modes, and close behavior.

use std::time::Duration;

use nsh_core::platform::{Idiom, Os};
use nsh_core::prelude::{px, size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage};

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
    app.idle(Duration::from_millis(50)).unwrap();
    assert!(
        app.window_state("main").unwrap().is_some_and(|s| !s.visible),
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
