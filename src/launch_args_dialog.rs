//! The launch-arguments dialog: per-target custom launch arguments for
//! Antigravity Classic, IDE, and CLI, defaulting to `--remote-debugging-port=0`
//! on GUI clients.

use nsh_base::{tab, tabs, theme};
use nsh_core::prelude::*;

use crate::launch::{
    append_launch_arg_if_missing, parse_launch_args, LaunchArgsConfig, LaunchTarget,
    TargetLaunchArgs, DEFAULT_GUI_LAUNCH_ARGS,
};
use crate::store::{self, Tone};
use crate::ui::{
    action, action_sm_disabled, modal_dialog, textarea, toggle_switch, ButtonKind, ValueTone,
};

/// What the dialog reports: the user asked to close it.
#[derive(Debug, Clone, PartialEq, Event)]
pub(crate) enum LaunchArgsDialogEvent {
    /// Close the dialog; nothing else changed.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetTab {
    Classic,
    Ide,
    Cli,
}

impl TargetTab {
    fn target(self) -> LaunchTarget {
        match self {
            Self::Classic => LaunchTarget::Classic,
            Self::Ide => LaunchTarget::Ide,
            Self::Cli => LaunchTarget::Cli,
        }
    }

    fn from_target(target: LaunchTarget) -> Self {
        match target {
            LaunchTarget::Classic => Self::Classic,
            LaunchTarget::Ide => Self::Ide,
            LaunchTarget::Cli => Self::Cli,
        }
    }

    fn toggle_label(self) -> &'static str {
        match self {
            Self::Classic => "启用经典版启动参数",
            Self::Ide => "启用 IDE 启动参数",
            Self::Cli => "启用 CLI 启动参数",
        }
    }

    fn input_label(self) -> &'static str {
        match self {
            Self::Classic => "经典版启动参数",
            Self::Ide => "IDE 启动参数",
            Self::Cli => "CLI 启动参数",
        }
    }
}

/// Modal dialog for configuring per-client launch arguments.
#[component]
pub(crate) fn LaunchArgsDialog(cx: Scope<LaunchArgsDialogEvent>) -> impl IntoElement {
    let initial = store::launch_args();
    let tab_now = signal(TargetTab::Classic);
    let classic_enabled = signal(initial.classic.enabled);
    let classic_args = signal(initial.classic.args);
    let ide_enabled = signal(initial.ide.enabled);
    let ide_args = signal(initial.ide.args);
    let cli_enabled = signal(initial.cli.enabled);
    let cli_args = signal(initial.cli.args);
    let validation_error: Signal<Option<String>> = signal(None);

    let reset_defaults = move || {
        let def = LaunchArgsConfig::default();
        classic_enabled.set(def.classic.enabled);
        classic_args.set(def.classic.args);
        ide_enabled.set(def.ide.enabled);
        ide_args.set(def.ide.args);
        cli_enabled.set(def.cli.enabled);
        cli_args.set(def.cli.args);
        validation_error.set(None);
    };

    let save = move || {
        let draft = LaunchArgsConfig {
            classic: TargetLaunchArgs {
                enabled: classic_enabled.get_untracked(),
                args: classic_args.get_untracked(),
            },
            ide: TargetLaunchArgs {
                enabled: ide_enabled.get_untracked(),
                args: ide_args.get_untracked(),
            },
            cli: TargetLaunchArgs {
                enabled: cli_enabled.get_untracked(),
                args: cli_args.get_untracked(),
            },
        };

        for target in [LaunchTarget::Classic, LaunchTarget::Ide, LaunchTarget::Cli] {
            if let Err(err) = draft.for_target(target).parsed() {
                tab_now.set(TargetTab::from_target(target));
                validation_error.set(Some(format!("{}：{err}", target.label())));
                return;
            }
        }

        store::set_launch_args(draft);
        store::set_notice("启动参数已保存", Tone::Ok);
        cx.emit(LaunchArgsDialogEvent::Close);
    };

    modal_dialog(
        540.0,
        move || cx.emit(LaunchArgsDialogEvent::Close),
        view()
            .gap_4()
            .child(
                view()
                    .gap_1()
                    .child(
                        text("启动参数设置")
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text("可分别为经典版、IDE 与 CLI 配置附加启动参数；空格或换行分隔，含空格路径请用双引号包裹。")
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(tab_row(tab_now))
            .child(
                view()
                    .min_h(px(164.0))
                    .gap_3()
                    .child(when(
                        move || tab_now.get() == TargetTab::Classic,
                        move || {
                            target_panel(
                                TargetTab::Classic,
                                classic_enabled,
                                classic_args,
                                validation_error,
                            )
                        },
                    ))
                    .child(when(
                        move || tab_now.get() == TargetTab::Ide,
                        move || {
                            target_panel(
                                TargetTab::Ide,
                                ide_enabled,
                                ide_args,
                                validation_error,
                            )
                        },
                    ))
                    .child(when(
                        move || tab_now.get() == TargetTab::Cli,
                        move || {
                            target_panel(
                                TargetTab::Cli,
                                cli_enabled,
                                cli_args,
                                validation_error,
                            )
                        },
                    )),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(action(ButtonKind::Ghost, "恢复默认", reset_defaults))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(action(ButtonKind::Secondary, "取消", move || {
                                cx.emit(LaunchArgsDialogEvent::Close);
                            }))
                            .child(action(ButtonKind::Primary, "保存设置", save)),
                    ),
            ),
    )
}

fn tab_row(current: Signal<TargetTab>) -> impl IntoElement {
    let item = move |value: TargetTab, label: &'static str| {
        let selected = move || current.get() == value;
        tab()
            .selected(selected)
            .on_press(move |_: &()| current.set(value))
            .px_3()
            .h(px(28.0))
            .items_center()
            .justify_center()
            .rounded(theme().radius)
            .child(text(label).text_xs().text_color(move || {
                if selected() {
                    theme().foreground
                } else {
                    theme().muted_foreground
                }
            }))
    };
    tabs()
        .flex_row()
        .self_start()
        .gap_1()
        .p_1()
        .rounded(theme().radius)
        .bg(move || theme().muted)
        .indicator_style(|s| {
            s.top_1()
                .bottom_1()
                .rounded(theme().radius)
                .bg(move || theme().background)
        })
        .child(item(TargetTab::Classic, "经典版"))
        .child(item(TargetTab::Ide, "IDE"))
        .child(item(TargetTab::Cli, "CLI (agy)"))
}

fn target_panel(
    target_tab: TargetTab,
    enabled: Signal<bool>,
    args: Signal<String>,
    validation_error: Signal<Option<String>>,
) -> impl IntoElement {
    let target = target_tab.target();
    let has_remote_debug = move || {
        enabled.get()
            && parse_launch_args(&args.get())
                .is_ok_and(|list| list.iter().any(|item| item == DEFAULT_GUI_LAUNCH_ARGS))
    };

    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(toggle_switch(
                    move || enabled.get(),
                    target_tab.toggle_label(),
                    Some("启用启动参数"),
                    move |next| {
                        enabled.set(next);
                        validation_error.set(None);
                    },
                ))
                .child(action_sm_disabled(
                    ButtonKind::Secondary,
                    "+ --remote-debugging-port=0",
                    has_remote_debug,
                    move || {
                        let next = append_launch_arg_if_missing(
                            &args.get_untracked(),
                            DEFAULT_GUI_LAUNCH_ARGS,
                        );
                        args.set(next);
                        enabled.set(true);
                        validation_error.set(None);
                    },
                )),
        )
        .child(
            view()
                .opacity(move || if enabled.get() { 1.0_f32 } else { 0.55_f32 })
                .child(
                    textarea(
                        move || args.get(),
                        "每行或空格分隔一个参数，例如：\n--remote-debugging-port=0\n--disable-gpu",
                        move |value: &str| {
                            args.set(value.to_owned());
                            validation_error.set(None);
                        },
                    )
                    .label(target_tab.input_label()),
                ),
        )
        .child(
            view().min_h(px(18.0)).child(
                text(move || {
                    if let Some(err) = validation_error.get() {
                        return err;
                    }
                    let raw = args.get();
                    match parse_launch_args(&raw) {
                        Err(err) => err,
                        Ok(_) if !enabled.get() => {
                            format!("已关闭，启动 {} 时不附加自定义参数", target.label())
                        }
                        Ok(list) if list.is_empty() => {
                            format!("已启用，但当前未填写 {} 的启动参数", target.label())
                        }
                        Ok(list) => {
                            format!("已启用，启动 {} 时将附加 {} 个参数", target.label(), list.len())
                        }
                    }
                })
                .text_xs()
                .text_color(move || {
                    if validation_error.get().is_some() || parse_launch_args(&args.get()).is_err() {
                        ValueTone::Bad.color()
                    } else {
                        theme().muted_foreground
                    }
                }),
            ),
        )
}
