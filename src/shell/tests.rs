use std::time::Duration;

use bento::testing::MemoryStorage;
use nsh_core::platform::{Idiom, Os};
use nsh_core::prelude::{px, size};
use nsh_core::time::unix_ms;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use crate::google::{AccountTier, ModelQuota};
use crate::store::{ThemeMode, seed_storage_entry_for_test};

const GONE: Duration = Duration::from_secs(5);

#[test]
fn selecting_accounts_updates_refresh_button_and_allows_batch_delete() {
    let now = unix_ms() as i64;
    let sample_models = || {
        vec![ModelQuota {
            name: "Gemini".to_owned(),
            remaining: 0.9,
            reset: None,
            weekly_remaining: Some(0.95),
            weekly_reset: None,
            is_weekly_only: false,
        }]
    };
    let entry = seed_storage_entry_for_test(
        vec![
            ("a@b.c", AccountTier::Ultra, sample_models(), Some(now)),
            ("d@e.f", AccountTier::Pro, sample_models(), Some(now)),
            ("g@h.i", AccountTier::Free, sample_models(), Some(now)),
        ],
        ThemeMode::Light,
    );

    let mut config = EngineConfig::new(Root::of::<crate::TestApp>());
    config.viewport = size(px(860.0), px(640.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(nsh_testing::MemoryStorage::new([entry]));
    let mut app = Headless::start(config).unwrap();

    app.wait_for("a@b.c").unwrap();
    assert!(app.screen().matches("role:button[全部刷新]").unwrap());
    assert!(!app.screen().matches("role:button[刷新选中账号]").unwrap());

    app.press("role:checkbox[选择 a@b.c]").unwrap();
    app.wait_for("已选 1/3 个（导出 / 刷新 / 删除仅含所选）")
        .unwrap();
    assert!(app.screen().matches("role:button[刷新选中账号]").unwrap());
    assert!(!app.screen().matches("role:button[全部刷新]").unwrap());

    app.press("role:checkbox[选择 d@e.f]").unwrap();
    app.wait_for("已选 2/3 个（导出 / 刷新 / 删除仅含所选）")
        .unwrap();

    app.press("role:button[删除]").unwrap();
    app.wait_for("确认删除 2 个账号").unwrap();
    app.press("role:button[确认删除]").unwrap();
    app.wait_for_gone("确认删除 2 个账号", GONE).unwrap();

    assert!(!app.screen().shows("a@b.c"));
    assert!(!app.screen().shows("d@e.f"));
    assert!(app.screen().shows("g@h.i"));
    assert!(app.screen().matches("role:button[全部刷新]").unwrap());
}

#[test]
fn tray_menu_stays_stable_across_busy_flips_and_taskbar_progress_updates_main_window() {
    use bento::shell::WindowProgressState;
    use nsh_core::desktop::DesktopCommand;
    use nsh_core::element::{Environment, Root as CoreRoot};
    use nsh_core::prelude::*;
    use nsh_core::{
        ApproxTextEngine, Command, Core, EventKind, EventPayload, MountBatch, MountItem, NodeId,
        PressEvent, ROOT_ID,
    };

    #[component]
    fn TrayAndProgressDriver() -> impl IntoElement {
        bento::shell::init_autostart_for_test(false);
        bento::shell::desktop_window(crate::APP_META.name, 720.0, 560.0, 48.0, || {
            view()
                .flex_1()
                .child(super::screen())
                .child(view().test_id("flip-busy").on_press(|| {
                    crate::store::set_busy(true);
                    crate::store::set_busy(false);
                }))
                .child(view().test_id("set-prog").on_press(|| {
                    crate::store::set_taskbar_progress(WindowProgressState::Normal, Some(0.5));
                }))
                .child(view().test_id("clear-prog").on_press(|| {
                    crate::store::clear_taskbar_progress();
                }))
        })
    }

    let mut core = Core::new(ApproxTextEngine, size(px(860.0), px(640.0)));
    core.set_components(nsh_base::registry());
    let env = Environment {
        os: Os::Windows,
        idiom: Idiom::Desktop,
        window: size(px(860.0), px(640.0)),
        ..Default::default()
    };
    core.set_environment(env);

    core.mount_root(&CoreRoot::of::<TrayAndProgressDriver>());
    let batch = core.commit().unwrap();

    let tray_cmds = |b: &MountBatch| -> usize {
        b.items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    MountItem::Command {
                        id: ROOT_ID,
                        command: Command::Desktop(cmd),
                    } if matches!(cmd.as_ref(), DesktopCommand::SetTray(_))
                )
            })
            .count()
    };
    let find_tid = |b: &MountBatch, tid: &str| -> NodeId {
        b.items
            .iter()
            .find_map(|item| match item {
                MountItem::ViewProps { id, props } if props.test_id.as_deref() == Some(tid) => {
                    Some(*id)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing test_id {tid}"))
    };
    let win_id = batch
        .items
        .iter()
        .find_map(|item| match item {
            MountItem::Command {
                id,
                command: Command::Desktop(cmd),
            } => match cmd.as_ref() {
                DesktopCommand::OpenWindow(open) if open.options.id == "main" => Some(*id),
                _ => None,
            },
            _ => None,
        })
        .expect("expected OpenWindow for main");

    assert_eq!(
        tray_cmds(&batch),
        1,
        "initial mount should install tray once"
    );

    let flip_id = find_tid(&batch, "flip-busy");
    let set_prog_id = find_tid(&batch, "set-prog");
    let clear_prog_id = find_tid(&batch, "clear-prog");

    assert!(core.component_event(
        flip_id,
        EventKind::Press,
        &EventPayload::Press(PressEvent::default()),
    ));
    let batch = core.commit().unwrap();
    assert_eq!(tray_cmds(&batch), 0, "busy flip must not re-install tray");

    assert!(core.component_event(
        set_prog_id,
        EventKind::Press,
        &EventPayload::Press(PressEvent::default()),
    ));
    let batch = core.commit().unwrap();
    let wp = batch
        .items
        .iter()
        .find_map(|item| match item {
            MountItem::Command {
                id,
                command: Command::Desktop(cmd),
            } if *id == win_id => match cmd.as_ref() {
                DesktopCommand::SetAttributes(a) => a.progress.flatten(),
                _ => None,
            },
            _ => None,
        })
        .expect("expected taskbar WindowProgress SetAttributes on main window");
    assert_eq!(wp.state, WindowProgressState::Normal);
    assert_eq!(wp.value, Some(Percentage(0.5)));

    assert!(core.component_event(
        clear_prog_id,
        EventKind::Press,
        &EventPayload::Press(PressEvent::default()),
    ));
    let batch = core.commit().unwrap();
    assert!(
        batch.items.iter().any(|item| match item {
            MountItem::Command {
                id,
                command: Command::Desktop(cmd),
            } if *id == win_id => matches!(
                cmd.as_ref(),
                DesktopCommand::SetAttributes(a) if a.progress == Some(None)
            ),
            _ => false,
        }),
        "expected clear_taskbar_progress to emit progress = Some(None)"
    );
}

#[test]
fn silent_startup_hides_window_keeps_tray_and_proxy_and_restores_on_tray_or_reopen() {
    use bento::shell::DEFAULT_WINDOW_PLACEMENT_KEY;
    use nsh_core::desktop::{
        DesktopCommand, MenuItem as TrayMenuItem, WindowMode, WindowPlacement, WindowRequest,
        WindowState,
    };
    use nsh_core::element::{Environment, Root as CoreRoot};
    use nsh_core::prelude::*;
    use nsh_core::{
        ApproxTextEngine, Command, Core, EventKind, EventPayload, MountBatch, MountItem, NodeId,
        PayloadValue, ROOT_ID,
    };

    let saved_placement = WindowPlacement::new(
        WindowMode::Normal,
        Bounds::new(point(px(140.0), px(90.0)), size(px(960.0), px(680.0))),
    );
    let saved_placement_json = serde_json::to_string(&saved_placement).unwrap();
    let state_entry = crate::seed_storage_entry_with_proxy_for_test(
        &[("silent@wonton.test", "Ultra")],
        true,
        "127.0.0.1",
        17890,
        None,
    );
    let storage = MemoryStorage::seeded([
        state_entry,
        (
            DEFAULT_WINDOW_PLACEMENT_KEY.to_owned(),
            saved_placement_json.clone(),
        ),
    ]);

    let setup = |backend: std::sync::Arc<MemoryStorage>| {
        let mut core = Core::new(ApproxTextEngine, size(px(860.0), px(640.0)));
        core.set_components(nsh_base::registry());
        let env = Environment {
            os: Os::Windows,
            idiom: Idiom::Desktop,
            window: size(px(860.0), px(640.0)),
            ..Default::default()
        };
        core.set_environment(env);
        core.set_storage(Some(backend));
        core
    };

    let find_main_id = |b: &MountBatch| -> NodeId {
        b.items
            .iter()
            .find_map(|item| match item {
                nsh_core::MountItem::Command {
                    id,
                    command: Command::Desktop(cmd),
                } => match cmd.as_ref() {
                    DesktopCommand::OpenWindow(open) if open.options.id == "main" => Some(*id),
                    _ => None,
                },
                _ => None,
            })
            .expect("expected OpenWindow for main")
    };

    let window_reqs = |b: &MountBatch, win_id: NodeId| -> Vec<WindowRequest> {
        b.items
            .iter()
            .filter_map(|item| match item {
                nsh_core::MountItem::Command {
                    id,
                    command: Command::Desktop(cmd),
                } if *id == win_id => match cmd.as_ref() {
                    DesktopCommand::Request(req) => Some(req.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };

    let mut silent_core = setup(storage.clone());
    silent_core.mount_root(&CoreRoot::of::<crate::SilentTestApp>());
    let batch = silent_core.commit().unwrap();
    let win_id = find_main_id(&batch);
    let reqs = window_reqs(&batch, win_id);
    assert!(
        reqs.contains(&WindowRequest::Hide),
        "silent startup must emit WindowRequest::Hide, got {reqs:?}"
    );
    assert!(
        reqs.contains(&WindowRequest::SetPlacement(saved_placement)),
        "silent startup must restore saved placement without showing, got {reqs:?}"
    );

    let tray = batch
        .items
        .iter()
        .find_map(|item| match item {
            nsh_core::MountItem::Command {
                id: ROOT_ID,
                command: Command::Desktop(cmd),
            } => match cmd.as_ref() {
                DesktopCommand::SetTray(Some(tray)) => Some(tray.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("silent startup must install system tray");

    assert!(bento::shell::has_silent_launch_arg([
        "Wonton.exe",
        "--silent"
    ]));
    assert!(!bento::shell::has_silent_launch_arg(["Wonton.exe"]));

    let texts: Vec<String> = batch
        .items
        .iter()
        .filter_map(|item| match item {
            MountItem::Text { text, .. } => Some(text.text.clone()),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().any(|t| t == "共 1 个"),
        "silent startup must load saved accounts into mounted screen; texts={texts:?}"
    );
    assert!(
        batch
            .items
            .iter()
            .any(|item| format!("{item:?}").contains("17890")),
        "silent startup must load saved proxy port (17890)"
    );
    let hidden_state = {
        let mut st = WindowState::new(
            Bounds::new(point(px(0.0), px(0.0)), size(px(860.0), px(640.0))),
            WindowPlacement::new(
                WindowMode::Normal,
                Bounds::new(point(px(0.0), px(0.0)), size(px(860.0), px(640.0))),
            ),
        );
        st.visible = false;
        st
    };
    let _ = silent_core.component_event(
        win_id,
        EventKind::Window,
        &EventPayload::Window(Box::new(nsh_core::desktop::WindowEvent::State(Box::new(
            hidden_state,
        )))),
    );
    let _ = silent_core.commit();
    assert_eq!(
        storage.get(DEFAULT_WINDOW_PLACEMENT_KEY).as_deref(),
        Some(saved_placement_json.as_str()),
        "hidden startup state must not clobber persisted placement"
    );

    assert!(silent_core.component_event(
        ROOT_ID,
        EventKind::Menu,
        &EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(tray.click)))]),
    ));
    let click_batch = silent_core.commit().unwrap();
    assert_eq!(
        window_reqs(&click_batch, win_id),
        vec![
            WindowRequest::Restore,
            WindowRequest::Show,
            WindowRequest::Focus
        ]
    );

    let show_item_id = tray
        .menu
        .iter()
        .find_map(|item| match item {
            TrayMenuItem::Action(action) if action.label == "显示主窗口" => Some(action.id),
            _ => None,
        })
        .expect("missing 显示主窗口 tray menu item");
    assert!(silent_core.component_event(
        ROOT_ID,
        EventKind::Menu,
        &EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(show_item_id)))]),
    ));
    let menu_batch = silent_core.commit().unwrap();
    assert_eq!(
        window_reqs(&menu_batch, win_id),
        vec![
            WindowRequest::Restore,
            WindowRequest::Show,
            WindowRequest::Focus
        ]
    );

    silent_core.reopened();
    let reopen_batch = silent_core.commit().unwrap();
    assert_eq!(
        window_reqs(&reopen_batch, win_id),
        vec![
            WindowRequest::Restore,
            WindowRequest::Show,
            WindowRequest::Focus
        ]
    );

    let about_item_id = tray
        .menu
        .iter()
        .find_map(|item| match item {
            TrayMenuItem::Action(action) if action.label == "关于与检查更新…" => {
                Some(action.id)
            }
            _ => None,
        })
        .expect("missing 关于与检查更新… tray menu item");
    assert!(silent_core.component_event(
        ROOT_ID,
        EventKind::Menu,
        &EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(about_item_id)))]),
    ));
    let about_batch = silent_core.commit().unwrap();
    assert_eq!(
        window_reqs(&about_batch, win_id),
        vec![
            WindowRequest::Restore,
            WindowRequest::Show,
            WindowRequest::Focus
        ]
    );
    assert!(
        about_batch.items.iter().any(|item| matches!(
            item,
            MountItem::Text { text, .. } if text.text == "版本更新"
        )),
        "tray About action should open About dialog"
    );

    let mut normal_core = setup(MemoryStorage::new());
    normal_core.mount_root(&CoreRoot::of::<crate::TestApp>());
    let normal_batch = normal_core.commit().unwrap();
    let normal_win_id = find_main_id(&normal_batch);
    assert!(
        !window_reqs(&normal_batch, normal_win_id).contains(&WindowRequest::Hide),
        "normal startup must not hide main window"
    );
}
