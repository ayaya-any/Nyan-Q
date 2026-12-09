pub mod update_dialog;

use crate::settings::update_dialog::open_update_dialog;
use crate::state::AppState;
use crate::ui::{hairline, page_header, setting_row, settings_section};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::link::Link;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, Styled as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, rems,
};
use nyanq_core::paths::AppPaths;
use nyanq_core::types::{AppSettings, CoreState, LogLevel};

pub struct SettingsView {
    app: Entity<AppState>,
    draft: AppSettings,
    dirty: bool,
    mixed_port_input: Entity<InputState>,
    controller_port_input: Entity<InputState>,
    delay_url_input: Entity<InputState>,
    core_path_input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(app: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = app.read(cx).settings.clone();
        let mixed_port_input =
            cx.new(|cx| InputState::new(window, cx).default_value(initial.mixed_port.to_string()));
        let controller_port_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(initial.controller_port.to_string())
        });
        let delay_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(nyanq_core::types::DEFAULT_DELAY_TEST_URL)
                .default_value(initial.delay_test_url.clone())
        });
        let core_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("留空自动查找应用目录内 mihomo.exe")
                .default_value(initial.core_path.clone())
        });

        let mut subs = Vec::new();
        subs.push(cx.observe(&app, |this, app, cx| {
            let live = app.read(cx).settings.clone();
            if !this.dirty {
                this.draft = live;
            } else {
                // Theme always stays in sync immediately
                this.draft.theme = live.theme;
            }
            cx.notify();
        }));

        for inp in [
            &mixed_port_input,
            &controller_port_input,
            &delay_url_input,
            &core_path_input,
        ] {
            subs.push(cx.subscribe(inp, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.dirty = true;
                    cx.notify();
                }
            }));
        }

        Self {
            app,
            draft: initial,
            dirty: false,
            mixed_port_input,
            controller_port_input,
            delay_url_input,
            core_path_input,
            _subs: subs,
        }
    }

    fn apply_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mixed: u16 = match self.mixed_port_input.read(cx).value().trim().parse() {
            Ok(p) if p >= 1 => p,
            _ => {
                self.app.update(cx, |s, cx| {
                    s.emit_notify(LogLevel::Error, "混合代理端口需为 1 ~ 65535 之间的整数", cx)
                });
                return;
            }
        };
        let ctrl: u16 = match self.controller_port_input.read(cx).value().trim().parse() {
            Ok(p) if p >= 1 => p,
            _ => {
                self.app.update(cx, |s, cx| {
                    s.emit_notify(LogLevel::Error, "控制器端口需为 1 ~ 65535 之间的整数", cx)
                });
                return;
            }
        };
        let mut next = self.draft.clone();
        next.mixed_port = mixed;
        next.controller_port = ctrl;
        next.delay_test_url = self.delay_url_input.read(cx).value().trim().to_string();
        next.core_path = self.core_path_input.read(cx).value().trim().to_string();
        next.theme = self.app.read(cx).settings.theme.clone();

        self.app.update(cx, |s, cx| s.update_settings(next, cx));
        let applied = self.app.read(cx).settings.clone();
        self.draft = applied.clone();
        self.dirty = false;
        self.mixed_port_input
            .update(cx, |i, cx| i.set_value(applied.mixed_port.to_string(), window, cx));
        self.controller_port_input.update(cx, |i, cx| {
            i.set_value(applied.controller_port.to_string(), window, cx)
        });
        self.app
            .update(cx, |s, cx| s.emit_notify(LogLevel::Info, "设置已保存并应用", cx));
        cx.notify();
    }

    fn browse_core_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 mihomo.exe 内核可执行文件".into()),
        });
        let inp = self.core_path_input.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.to_string_lossy().into_owned();
                let _ = cx.update(|window, cx| {
                    inp.update(cx, |i, cx| i.set_value(path_str.clone(), window, cx));
                    let _ = this.update(cx, |view, cx| {
                        view.draft.core_path = path_str;
                        view.dirty = true;
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.app.read(cx);
        let theme_str = state.settings.theme.clone();
        let core_state = state.core_state;
        let core_ver = state.core_version.clone();
        let update_checking = state.update_checking;
        let update_status = state.update_status_text.clone();
        let latest_update = state.latest_update.clone();

        let mut header_actions = Vec::new();
        if self.dirty {
            header_actions.push(Tag::warning().small().child("有未保存修改").into_any_element());
        }
        header_actions.push(
            Button::new("settings-apply")
                .primary()
                .small()
                .icon(IconName::Check)
                .label(if self.dirty { "保存并应用" } else { "已应用" })
                .disabled(!self.dirty)
                .on_click(cx.listener(|this, _, window, cx| this.apply_draft(window, cx)))
                .into_any_element(),
        );

        // ---- 1. 外观 ----
        let theme_ix = match theme_str.as_str() {
            "light" => 1,
            "system" => 2,
            _ => 0,
        };
        let app_theme = self.app.clone();
        let appearance_section = settings_section(
            "外观",
            Some("切换深色、浅色或跟随 Windows 系统外观，立即生效"),
            [setting_row(
                "主题模式",
                "应用界面与代码编辑器主题",
                TabBar::new("settings-theme-tabs")
                    .segmented()
                    .small()
                    .selected_index(theme_ix)
                    .on_click(move |ix, _, cx| {
                        let target = match *ix {
                            1 => "light",
                            2 => "system",
                            _ => "dark",
                        };
                        app_theme.update(cx, |s, cx| s.set_theme(target, cx));
                    })
                    .child(Tab::new().label("深色"))
                    .child(Tab::new().label("浅色"))
                    .child(Tab::new().label("跟随系统")),
                cx,
            )
            .into_any_element()],
            cx,
        );

        // ---- 2. 网络 ----
        let network_section = settings_section(
            "网络",
            Some("端口、局域网共享、IPv6、TUN 虚拟网卡与测速目标设置"),
            [
                setting_row(
                    "混合代理端口",
                    "HTTP / SOCKS5 混合监听端口（默认 7890）",
                    div().w(rems(7.0)).child(Input::new(&self.mixed_port_input).small()),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "外部控制器端口",
                    "Mihomo RESTful API 本地回环端口（默认 9090）",
                    div()
                        .w(rems(7.0))
                        .child(Input::new(&self.controller_port_input).small()),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "允许局域网连接",
                    "开放局域网内其他设备通过本机内网 IP 使用代理",
                    Switch::new("settings-allow-lan")
                        .checked(self.draft.allow_lan)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.allow_lan = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "启用 IPv6",
                    "允许内核处理与转发 IPv6 流量",
                    Switch::new("settings-ipv6")
                        .checked(self.draft.ipv6)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.ipv6 = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "TUN 模式",
                    "启用虚拟网卡全局代理（首次启用将安装 NyanQHelperService）",
                    Switch::new("settings-tun")
                        .checked(self.draft.tun_enabled)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.tun_enabled = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "延迟测试地址",
                    "节点测速时请求的轻量 HTTP 204 端点",
                    div().w_72().child(Input::new(&self.delay_url_input).small()),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        // ---- 3. 启动与行为 ----
        let behavior_section = settings_section(
            "启动与行为",
            Some("控制开机启动与主窗口关闭行为"),
            [
                setting_row(
                    "开机自动启动",
                    "登录 Windows 时自动在后台运行 Nyan-Q",
                    Switch::new("settings-autolaunch")
                        .checked(self.draft.auto_launch)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.auto_launch = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "启动时最小化到托盘",
                    "自动启动或正常启动后隐藏主窗口，仅驻留托盘",
                    Switch::new("settings-start-min")
                        .checked(self.draft.start_minimized)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.start_minimized = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "关闭窗口时最小化到托盘",
                    "点击关闭按钮时保持代理在后台运行而非退出应用",
                    Switch::new("settings-close-tray")
                        .checked(self.draft.close_to_tray)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.close_to_tray = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        // ---- 4. 日志 ----
        let app_log_ix = match self.draft.app_log_level.as_str() {
            "error" => 0,
            "warning" => 1,
            "debug" => 3,
            _ => 2,
        };
        let log_section = settings_section(
            "日志",
            Some("应用本地诊断日志记录级别与文件落盘选项"),
            [
                setting_row(
                    "应用日志级别",
                    "控制写入 nyan-q.log 的最低日志级别",
                    TabBar::new("settings-app-log-level")
                        .segmented()
                        .small()
                        .selected_index(app_log_ix)
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.draft.app_log_level = match *ix {
                                0 => "error",
                                1 => "warning",
                                3 => "debug",
                                _ => "info",
                            }
                            .to_string();
                            this.dirty = true;
                            cx.notify();
                        }))
                        .child(Tab::new().label("错误"))
                        .child(Tab::new().label("警告"))
                        .child(Tab::new().label("信息"))
                        .child(Tab::new().label("调试")),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "写入日志文件",
                    "将应用日志自动轮转保存至数据目录 nyan-q.log（最大 2 MiB）",
                    Switch::new("settings-log-file")
                        .checked(self.draft.app_log_to_file)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.app_log_to_file = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        // ---- 5. 内核 ----
        let core_log_ix = match self.draft.log_level.as_str() {
            "silent" => 0,
            "error" => 1,
            "warning" => 2,
            "debug" => 4,
            _ => 3,
        };
        let resolved_core = AppPaths::resolve_core_path(&self.core_path_input.read(cx).value());
        let data_dir_str = AppPaths::data_dir().to_string_lossy().into_owned();
        let app_restart = self.app.clone();

        let core_tag = match core_state {
            CoreState::Running => Tag::success().small().child(if core_ver.is_empty() {
                "运行中".to_string()
            } else {
                format!("运行中 · {core_ver}")
            }),
            CoreState::Starting => Tag::info().small().child("启动中…"),
            CoreState::Failed => Tag::danger().small().child("运行异常"),
            _ => Tag::secondary().small().child(core_state.label_zh()),
        };

        let core_section = settings_section(
            "内核",
            Some("Mihomo 内核进程控制、路径定位与数据目录管理"),
            [
                setting_row(
                    "当前内核状态",
                    resolved_core
                        .as_ref()
                        .map(|p| format!("已检测：{}", p.to_string_lossy()))
                        .unwrap_or_else(|| "未检测到 mihomo.exe，请手动指定".to_string()),
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(core_tag)
                        .child(
                            Button::new("settings-restart-core")
                                .secondary()
                                .small()
                                .icon(IconName::RotateCcw)
                                .label("重启内核")
                                .on_click(move |_, _, cx| {
                                    app_restart.update(cx, |s, cx| s.restart_core(cx));
                                }),
                        ),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "Mihomo 可执行文件",
                    "留空时优先查找安装目录 core/mihomo.exe",
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().w_64().child(Input::new(&self.core_path_input).small()))
                        .child(
                            Button::new("settings-browse-core")
                                .secondary()
                                .small()
                                .label("浏览…")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_core_path(window, cx)
                                })),
                        ),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "内核日志级别",
                    "写入运行时配置的 Mihomo log-level 字段",
                    TabBar::new("settings-core-log-level")
                        .segmented()
                        .small()
                        .selected_index(core_log_ix)
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.draft.log_level = match *ix {
                                0 => "silent",
                                1 => "error",
                                2 => "warning",
                                4 => "debug",
                                _ => "info",
                            }
                            .to_string();
                            this.dirty = true;
                            cx.notify();
                        }))
                        .child(Tab::new().label("静默"))
                        .child(Tab::new().label("错误"))
                        .child(Tab::new().label("警告"))
                        .child(Tab::new().label("信息"))
                        .child(Tab::new().label("调试")),
                    cx,
                )
                .into_any_element(),
                setting_row(
                    "数据目录",
                    data_dir_str,
                    Button::new("settings-open-datadir")
                        .secondary()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label("打开目录")
                        .on_click(|_, _, _| {
                            let dir = AppPaths::data_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = nyanq_core::update_checker::UpdateChecker::reveal_in_explorer(
                                &dir,
                            );
                        }),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        // ---- 6. 关于 ----
        let app_check_upd = self.app.clone();
        let app_open_upd = self.app.clone();
        let about_section = settings_section(
            "关于",
            None,
            [
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .py_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_3()
                            .child(img("app/app.png").size_10().rounded(cx.theme().radius))
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_semibold()
                                                    .child(format!("Nyan-Q v{}", nyanq_core::VERSION)),
                                            )
                                            .child(
                                                Tag::secondary()
                                                    .small()
                                                    .child("GPUI Kit · Rust · Mihomo"),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_3()
                                            .text_xs()
                                            .child(
                                                Link::new("about-repo-link")
                                                    .href(nyanq_core::REPOSITORY_URL)
                                                    .child("GitHub · Nyan-Q"),
                                            )
                                            .child(
                                                Link::new("about-mihomo-link")
                                                    .href("https://github.com/MetaCubeX/mihomo")
                                                    .child("GitHub · Mihomo"),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .when_some(latest_update.clone(), |el, upd| {
                                let app_u = app_open_upd.clone();
                                el.child(
                                    Button::new("settings-open-update-dialog")
                                        .primary()
                                        .small()
                                        .icon(IconName::Download)
                                        .label(format!("更新到 v{}…", upd.version))
                                        .on_click(move |_, window, cx| {
                                            open_update_dialog(app_u.clone(), upd.clone(), window, cx);
                                        }),
                                )
                            })
                            .child(
                                Button::new("settings-check-update")
                                    .secondary()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label("检查更新")
                                    .loading(update_checking)
                                    .on_click(move |_, _, cx| {
                                        app_check_upd.update(cx, |s, cx| s.check_for_updates(true, cx));
                                    }),
                            ),
                    )
                    .into_any_element(),
                div()
                    .when(!update_status.is_empty(), |el| {
                        el.text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(update_status)
                    })
                    .into_any_element(),
                hairline(cx).into_any_element(),
                setting_row(
                    "自动检查更新",
                    "每 24 小时在后台静默检查 GitHub 新版本发布",
                    Switch::new("settings-auto-update")
                        .checked(self.draft.auto_check_update)
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.auto_check_update = *c;
                            this.dirty = true;
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        v_flex()
            .id("settings-page-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_4()
            .child(page_header(
                "设置",
                "配置代理网络、系统行为、内核参数与自动更新",
                header_actions,
                cx,
            ))
            .child(appearance_section)
            .child(network_section)
            .child(behavior_section)
            .child(log_section)
            .child(core_section)
            .child(about_section)
    }
}
