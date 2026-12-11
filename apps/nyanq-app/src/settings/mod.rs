pub mod update_dialog;

use crate::assets::app_icon_source;
use crate::settings::update_dialog::open_update_dialog;
use crate::state::AppState;
use crate::theme::nyan_palette;
use crate::ui::{
    PillTone, m3_icon_btn, m3_pill, m3_segmented, m3_text_input, m3_tonal_icon_btn, page_header,
    setting_row_with_icon, settings_section, workspace_page,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, Styled as _, Subscription, Window, div, img,
    prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::paths::AppPaths;
use nyanq_core::types::{AppSettings, CoreState, LogLevel};

#[derive(Clone, Copy)]
enum SettingsInput {
    MixedPort,
    ControllerPort,
    DelayUrl,
    CorePath,
}

impl SettingsInput {
    const ALL: [Self; 4] = [
        Self::MixedPort,
        Self::ControllerPort,
        Self::DelayUrl,
        Self::CorePath,
    ];

    fn value(self, settings: &AppSettings) -> String {
        match self {
            Self::MixedPort => settings.mixed_port.to_string(),
            Self::ControllerPort => settings.controller_port.to_string(),
            Self::DelayUrl => settings.delay_test_url.clone(),
            Self::CorePath => settings.core_path.clone(),
        }
    }
}

#[derive(Default, PartialEq, Eq)]
struct SettingsDraft {
    edited_inputs: [bool; 4],
    allow_lan: Option<bool>,
    ipv6: Option<bool>,
    tun_enabled: Option<bool>,
    auto_launch: Option<bool>,
    start_minimized: Option<bool>,
    close_to_tray: Option<bool>,
    app_log_level: Option<&'static str>,
    app_log_to_file: Option<bool>,
    log_level: Option<&'static str>,
    auto_check_update: Option<bool>,
}

pub struct SettingsView {
    app: Entity<AppState>,
    draft: SettingsDraft,
    inputs: [Entity<InputState>; 4],
    _subs: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(app: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = app.read(cx).settings.clone();
        let inputs = SettingsInput::ALL.map(|field| {
            cx.new(|cx| {
                let input = InputState::new(window, cx).default_value(field.value(&initial));
                match field {
                    SettingsInput::DelayUrl => {
                        input.placeholder(nyanq_core::types::DEFAULT_DELAY_TEST_URL)
                    }
                    SettingsInput::CorePath => {
                        input.placeholder("留空自动查找应用目录内 mihomo.exe")
                    }
                    _ => input,
                }
            })
        });

        let mut subs = vec![cx.observe_in(&app, window, |this, _, window, cx| {
            this.sync_inputs(window, cx);
            cx.notify();
        })];
        for field in SettingsInput::ALL {
            subs.push(
                cx.subscribe(&inputs[field as usize], move |this, input, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        let live = field.value(&this.app.read(cx).settings);
                        this.draft.edited_inputs[field as usize] =
                            input.read(cx).value().as_str() != live;
                        cx.notify();
                    }
                }),
            );
        }

        Self {
            app,
            draft: SettingsDraft::default(),
            inputs,
            _subs: subs,
        }
    }

    fn input(&self, field: SettingsInput) -> &Entity<InputState> {
        &self.inputs[field as usize]
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for field in SettingsInput::ALL {
            if self.draft.edited_inputs[field as usize] {
                continue;
            }
            let live = field.value(&self.app.read(cx).settings);
            let input = self.input(field);
            if input.read(cx).value().as_str() != live {
                input.update(cx, |input, cx| input.set_value(live, window, cx));
            }
        }
    }

    fn edited_settings(&self, cx: &App) -> Result<AppSettings, String> {
        let mut settings = self.app.read(cx).settings.clone();
        for field in SettingsInput::ALL {
            if !self.draft.edited_inputs[field as usize] {
                continue;
            }
            let value = self.input(field).read(cx).value();
            let value = value.trim();
            let port = || value.parse::<u16>().ok().filter(|&port| port > 0);
            match field {
                SettingsInput::MixedPort => {
                    settings.mixed_port =
                        port().ok_or_else(|| "混合代理端口需为 1 ~ 65535 之间的整数".to_string())?
                }
                SettingsInput::ControllerPort => {
                    settings.controller_port =
                        port().ok_or_else(|| "控制器端口需为 1 ~ 65535 之间的整数".to_string())?
                }
                SettingsInput::DelayUrl => settings.delay_test_url = value.to_string(),
                SettingsInput::CorePath => settings.core_path = value.to_string(),
            }
        }
        settings.allow_lan = self.draft.allow_lan.unwrap_or(settings.allow_lan);
        settings.ipv6 = self.draft.ipv6.unwrap_or(settings.ipv6);
        settings.tun_enabled = self.draft.tun_enabled.unwrap_or(settings.tun_enabled);
        settings.auto_launch = self.draft.auto_launch.unwrap_or(settings.auto_launch);
        settings.start_minimized = self
            .draft
            .start_minimized
            .unwrap_or(settings.start_minimized);
        settings.close_to_tray = self.draft.close_to_tray.unwrap_or(settings.close_to_tray);
        settings.app_log_level = self
            .draft
            .app_log_level
            .map(str::to_string)
            .unwrap_or(settings.app_log_level);
        settings.app_log_to_file = self
            .draft
            .app_log_to_file
            .unwrap_or(settings.app_log_to_file);
        settings.log_level = self
            .draft
            .log_level
            .map(str::to_string)
            .unwrap_or(settings.log_level);
        settings.auto_check_update = self
            .draft
            .auto_check_update
            .unwrap_or(settings.auto_check_update);
        Ok(settings)
    }

    fn apply_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self
            .edited_settings(cx)
            .and_then(|next| self.app.update(cx, |s, cx| s.update_settings(next, cx)));
        if let Err(error) = result {
            self.app
                .update(cx, |s, cx| s.emit_notify(LogLevel::Error, error, cx));
            return;
        }

        self.draft = SettingsDraft::default();
        self.sync_inputs(window, cx);
        self.app
            .update(cx, |s, cx| s.emit_notify(LogLevel::Info, "设置已保存", cx));
        cx.notify();
    }

    fn browse_core_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 mihomo.exe 内核可执行文件".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let path = path.to_string_lossy().into_owned();
                let _ = this.update_in(cx, |view, window, cx| {
                    let field = SettingsInput::CorePath;
                    view.draft.edited_inputs[field as usize] =
                        path != field.value(&view.app.read(cx).settings);
                    view.input(field)
                        .update(cx, |input, cx| input.set_value(path, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = nyan_palette(cx);
        let state = self.app.read(cx);
        let theme_str = state.settings.theme.clone();
        let core_state = state.core_state;
        let core_ver = state.core_version.clone();
        let update_checking = state.update_checking;
        let update_status = state.update_status_text.clone();
        let latest_update = state.latest_update.clone();

        let dirty = self.draft != SettingsDraft::default();
        let mut header_actions = Vec::new();
        if dirty {
            header_actions.push(m3_pill("未保存", PillTone::Warning, true, cx).into_any_element());
        }
        header_actions.push(
            Button::new("settings-apply")
                .when(dirty, |button| button.primary())
                .h_10()
                .px_4()
                .icon(IconName::Check)
                .label(if dirty {
                    "保存并应用"
                } else {
                    "已应用"
                })
                .disabled(!dirty)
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
            Some("主题会立即应用到整个界面。"),
            [setting_row_with_icon(
                IconName::Palette,
                "主题模式",
                "应用界面与代码编辑器主题",
                div().w(px(330.)).child(m3_segmented(
                    "settings-theme-tabs",
                    &["深色", "浅色", "跟随系统"],
                    theme_ix,
                    true,
                    move |ix, _, cx| {
                        let target = match ix {
                            1 => "light",
                            2 => "system",
                            _ => "dark",
                        };
                        app_theme.update(cx, |s, cx| s.set_theme(target, cx));
                    },
                    cx,
                )),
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
                setting_row_with_icon(
                    IconName::ArrowLeftRight,
                    "混合代理端口",
                    "HTTP / SOCKS5 共用端口",
                    div().w(rems(7.25)).child(
                        m3_text_input(self.input(SettingsInput::MixedPort), cx)
                            .text_center()
                            .aria_label("混合代理端口"),
                    ),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::SlidersHorizontal,
                    "外部控制器端口",
                    "本机 RESTful API，仅监听 127.0.0.1",
                    div().w(rems(7.25)).child(
                        m3_text_input(self.input(SettingsInput::ControllerPort), cx)
                            .text_center()
                            .aria_label("外部控制器端口"),
                    ),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::Wifi,
                    "允许局域网连接",
                    "开放局域网内其他设备通过本机内网 IP 使用代理",
                    Switch::new("settings-allow-lan")
                        .large()
                        .accessibility_label("允许局域网连接")
                        .checked(self.draft.allow_lan.unwrap_or(state.settings.allow_lan))
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.allow_lan =
                                (*c != this.app.read(cx).settings.allow_lan).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::Globe,
                    "启用 IPv6",
                    "允许内核处理与转发 IPv6 流量",
                    Switch::new("settings-ipv6")
                        .large()
                        .accessibility_label("启用 IPv6")
                        .checked(self.draft.ipv6.unwrap_or(state.settings.ipv6))
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.ipv6 = (*c != this.app.read(cx).settings.ipv6).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::Shield,
                    "TUN 模式",
                    "启用虚拟网卡全局代理（首次启用将安装 NyanQHelperService）",
                    Switch::new("settings-tun")
                        .large()
                        .accessibility_label("TUN 模式")
                        .checked(self.draft.tun_enabled.unwrap_or(state.settings.tun_enabled))
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.tun_enabled =
                                (*c != this.app.read(cx).settings.tun_enabled).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::Gauge,
                    "延迟测试地址",
                    "节点测速时请求的轻量 HTTP 204 端点",
                    div().w(px(310.)).child(
                        m3_text_input(self.input(SettingsInput::DelayUrl), cx)
                            .aria_label("延迟测试地址"),
                    ),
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
                setting_row_with_icon(
                    IconName::Power,
                    "开机自动启动",
                    "登录 Windows 时自动在后台运行 Nyan-Q",
                    Switch::new("settings-autolaunch")
                        .large()
                        .accessibility_label("开机自动启动")
                        .checked(self.draft.auto_launch.unwrap_or(state.settings.auto_launch))
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.auto_launch =
                                (*c != this.app.read(cx).settings.auto_launch).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::Minimize,
                    "启动时最小化到托盘",
                    "自动启动或正常启动后隐藏主窗口，仅驻留托盘",
                    Switch::new("settings-start-min")
                        .large()
                        .accessibility_label("启动时最小化到托盘")
                        .checked(
                            self.draft
                                .start_minimized
                                .unwrap_or(state.settings.start_minimized),
                        )
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.start_minimized =
                                (*c != this.app.read(cx).settings.start_minimized).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::PanelLeftClose,
                    "关闭窗口时隐藏到托盘",
                    "点击关闭按钮时保持代理在后台运行而非退出应用",
                    Switch::new("settings-close-tray")
                        .large()
                        .accessibility_label("关闭窗口时隐藏到托盘")
                        .checked(
                            self.draft
                                .close_to_tray
                                .unwrap_or(state.settings.close_to_tray),
                        )
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.close_to_tray =
                                (*c != this.app.read(cx).settings.close_to_tray).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        // ---- 4. 日志 ----
        let app_log_ix = match self
            .draft
            .app_log_level
            .unwrap_or(state.settings.app_log_level.as_str())
        {
            "error" => 0,
            "warning" => 1,
            "debug" => 3,
            _ => 2,
        };
        let view_for_app_log = cx.entity();
        let log_section = settings_section(
            "日志",
            Some("应用本地诊断日志记录级别与文件落盘选项"),
            [
                setting_row_with_icon(
                    IconName::Terminal,
                    "应用日志级别",
                    "控制写入 nyan-q.log 的最低日志级别",
                    div().w(px(390.)).child(m3_segmented(
                        "settings-app-log-level",
                        &["错误", "警告", "信息", "调试"],
                        app_log_ix,
                        true,
                        move |ix, _, cx| {
                            view_for_app_log.update(cx, |this, cx| {
                                let level = match ix {
                                    0 => "error",
                                    1 => "warning",
                                    3 => "debug",
                                    _ => "info",
                                };
                                this.draft.app_log_level = (level
                                    != this.app.read(cx).settings.app_log_level)
                                    .then_some(level);
                                cx.notify();
                            });
                        },
                        cx,
                    )),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::FileText,
                    "写入日志文件",
                    "将应用日志自动轮转保存至数据目录 nyan-q.log（最大 2 MiB）",
                    Switch::new("settings-log-file")
                        .large()
                        .accessibility_label("写入日志文件")
                        .checked(
                            self.draft
                                .app_log_to_file
                                .unwrap_or(state.settings.app_log_to_file),
                        )
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.app_log_to_file =
                                (*c != this.app.read(cx).settings.app_log_to_file).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        // ---- 5. 内核 ----
        let core_log_ix = match self
            .draft
            .log_level
            .unwrap_or(state.settings.log_level.as_str())
        {
            "silent" => 0,
            "error" => 1,
            "warning" => 2,
            "debug" => 4,
            _ => 3,
        };
        let resolved_core =
            AppPaths::resolve_core_path(&self.input(SettingsInput::CorePath).read(cx).value());
        let data_dir_str = AppPaths::data_dir().to_string_lossy().into_owned();
        let app_restart = self.app.clone();
        let view_for_core_log = cx.entity();

        let (core_pill_text, core_pill_tone) = match core_state {
            CoreState::Running => (
                if core_ver.is_empty() {
                    "运行中".to_string()
                } else {
                    format!("运行中 · {core_ver}")
                },
                PillTone::Success,
            ),
            CoreState::Starting => ("正在启动".to_string(), PillTone::Warning),
            CoreState::Stopping => ("正在停止".to_string(), PillTone::Warning),
            CoreState::Failed => ("运行异常".to_string(), PillTone::Danger),
            CoreState::Stopped => ("已停止".to_string(), PillTone::Neutral),
        };

        let core_section = settings_section(
            "内核",
            Some("Mihomo 内核进程控制、路径定位与数据目录管理"),
            [
                setting_row_with_icon(
                    IconName::Cpu,
                    "当前内核",
                    "由 Nyan-Q 托管的 Mihomo 代理核心运行状态",
                    m3_pill(core_pill_text.clone(), core_pill_tone, true, cx),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::RotateCcw,
                    "重启内核",
                    "立即重新加载当前激活配置并重启 Mihomo 进程",
                    Button::new("settings-restart-core")
                        .secondary()
                        .h_8()
                        .px_3p5()
                        .icon(IconName::RotateCcw)
                        .label("重启")
                        .on_click(move |_, _, cx| {
                            app_restart.update(cx, |s, cx| s.restart_core(cx));
                        }),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::FolderOpen,
                    "Mihomo 可执行文件",
                    resolved_core
                        .as_ref()
                        .map(|path| format!("已检测到 · {}", path.to_string_lossy()))
                        .unwrap_or_else(|| "留空时优先查找应用目录 mihomo.exe".to_string()),
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().w(rems(17.5)).child(
                                m3_text_input(self.input(SettingsInput::CorePath), cx)
                                    .aria_label("Mihomo 可执行文件"),
                            ),
                        )
                        .child(
                            m3_icon_btn(
                                "settings-browse-core",
                                IconName::FolderOpen,
                                "选择 mihomo.exe",
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.browse_core_path(window, cx)
                                }),
                            ),
                        ),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::Terminal,
                    "内核日志级别",
                    "写入运行时配置的 Mihomo log-level 字段",
                    div().w(px(390.)).child(m3_segmented(
                        "settings-core-log-level",
                        &["静默", "错误", "警告", "信息", "调试"],
                        core_log_ix,
                        true,
                        move |ix, _, cx| {
                            view_for_core_log.update(cx, |this, cx| {
                                let level = match ix {
                                    0 => "silent",
                                    1 => "error",
                                    2 => "warning",
                                    4 => "debug",
                                    _ => "info",
                                };
                                this.draft.log_level = (level
                                    != this.app.read(cx).settings.log_level)
                                    .then_some(level);
                                cx.notify();
                            });
                        },
                        cx,
                    )),
                    cx,
                )
                .into_any_element(),
                setting_row_with_icon(
                    IconName::FolderOpen,
                    "数据目录",
                    data_dir_str,
                    Button::new("settings-open-datadir")
                        .secondary()
                        .h_8()
                        .px_3p5()
                        .icon(IconName::FolderOpen)
                        .label("打开")
                        .on_click(|_, _, _| {
                            let dir = AppPaths::data_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            let _ =
                                nyanq_core::update_checker::UpdateChecker::reveal_in_explorer(&dir);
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
        let about_kernel_label = if core_ver.is_empty() {
            "Mihomo".to_string()
        } else {
            format!("Mihomo {core_ver}")
        };
        let about_top_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_4()
            .px_1()
            .py_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_3p5()
                    .child(
                        img(app_icon_source(48.0, window.scale_factor()))
                            .w(px(48.))
                            .h(px(48.))
                            .rounded(px(12.)),
                    )
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(p.on_surface)
                                    .child(format!("Nyan-Q {}", nyanq_core::VERSION)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.on_surface_variant)
                                    .child("Rust · GPUI Kit · Mihomo 桌面客户端"),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.6875))
                                    .text_color(p.on_surface_variant)
                                    .child("开源项目 · MIT License · 本地配置与订阅数据不上传"),
                            )
                            .when(!update_status.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_size(rems(0.6875))
                                        .text_color(p.primary)
                                        .child(update_status),
                                )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1p5()
                    .when_some(latest_update.clone(), |el, upd| {
                        el.child(m3_pill(
                            format!("发现 v{}", upd.version),
                            PillTone::Primary,
                            true,
                            cx,
                        ))
                    })
                    .child(m3_pill(about_kernel_label, core_pill_tone, false, cx))
                    .child(
                        m3_tonal_icon_btn(
                            "about-repo-btn",
                            IconName::Code,
                            "打开 Nyan-Q GitHub 仓库",
                        )
                        .on_click(|_, _, cx| cx.open_url(nyanq_core::REPOSITORY_URL)),
                    )
                    .child(
                        m3_tonal_icon_btn(
                            "about-mihomo-btn",
                            IconName::Cpu,
                            "打开 Mihomo GitHub 仓库",
                        )
                        .on_click(|_, _, cx| cx.open_url("https://github.com/MetaCubeX/mihomo")),
                    )
                    .child(if let Some(upd) = latest_update {
                        Button::new("settings-open-update-dialog")
                            .primary()
                            .rounded(px(9999.))
                            .icon(IconName::Download)
                            .tooltip(format!("下载并安装 v{}", upd.version))
                            .on_click(move |_, window, cx| {
                                open_update_dialog(app_open_upd.clone(), upd.clone(), window, cx);
                            })
                    } else {
                        m3_tonal_icon_btn(
                            "settings-check-update",
                            IconName::RefreshCw,
                            "检查新版本",
                        )
                        .loading(update_checking)
                        .on_click(move |_, _, cx| {
                            app_check_upd.update(cx, |s, cx| s.check_for_updates(true, cx));
                        })
                    }),
            );

        let about_section = settings_section(
            "关于",
            None,
            [
                about_top_row.into_any_element(),
                setting_row_with_icon(
                    IconName::Download,
                    "自动检查更新",
                    "每 24 小时在后台静默检查 GitHub 新版本发布",
                    Switch::new("settings-auto-update")
                        .large()
                        .accessibility_label("自动检查更新")
                        .checked(
                            self.draft
                                .auto_check_update
                                .unwrap_or(state.settings.auto_check_update),
                        )
                        .on_change(cx.listener(|this, c: &bool, _, cx| {
                            this.draft.auto_check_update =
                                (*c != this.app.read(cx).settings.auto_check_update).then_some(*c);
                            cx.notify();
                        })),
                    cx,
                )
                .into_any_element(),
            ],
            cx,
        );

        workspace_page()
            .child(page_header(
                "设置",
                "调整外观、网络端口与内核行为。",
                header_actions,
                cx,
            ))
            .child(
                v_flex()
                    .id("settings-page-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .pt_0p5()
                    .pr_4()
                    .pb_2()
                    .gap_3p5()
                    .children([
                        appearance_section,
                        network_section,
                        behavior_section,
                        log_section,
                        core_section,
                        about_section,
                    ]),
            )
    }
}
