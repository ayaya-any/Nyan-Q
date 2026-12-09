use crate::connections::ConnectionsView;
use crate::dashboard::{DashboardEvent, DashboardView};
use crate::editor::{ConfigEditorView, EditorEvent, ScriptEditorView};
use crate::logs::LogsView;
use crate::profiles::{ProfilesEvent, ProfilesView};
use crate::proxies::ProxiesView;
use crate::rules::RulesView;
use crate::scripts::dialogs::open_script_update_diff_dialog;
use crate::scripts::{ScriptsEvent, ScriptsView};
use crate::settings::SettingsView;
use crate::settings::update_dialog::open_update_dialog;
use crate::single_instance::SingleInstanceGuard;
use crate::state::{AppEvent, AppState};
use crate::theme::apply_app_theme;
use crate::tray::{TrayAction, TrayController};
use crate::ui::{hairline, status_dot};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, actions, div, img, prelude::FluentBuilder as _, rems,
};
use nyanq_core::formatters::format_duration;
use nyanq_core::settings::SettingsStore;
use nyanq_core::types::{CoreState, LogLevel};
use std::sync::Arc;
use std::time::Duration;

actions!(
    nyanq,
    [
        NavDashboard,
        NavProxies,
        NavProfiles,
        NavConnections,
        NavRules,
        NavLogs,
        NavScripts,
        NavSettings,
        QuitApp,
    ]
);

pub fn bind_shell_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-1", NavDashboard, Some("NyanShell")),
        KeyBinding::new("ctrl-2", NavProxies, Some("NyanShell")),
        KeyBinding::new("ctrl-3", NavProfiles, Some("NyanShell")),
        KeyBinding::new("ctrl-4", NavConnections, Some("NyanShell")),
        KeyBinding::new("ctrl-5", NavRules, Some("NyanShell")),
        KeyBinding::new("ctrl-6", NavLogs, Some("NyanShell")),
        KeyBinding::new("ctrl-7", NavScripts, Some("NyanShell")),
        KeyBinding::new("ctrl-8", NavSettings, Some("NyanShell")),
        KeyBinding::new("ctrl-,", NavSettings, Some("NyanShell")),
        KeyBinding::new("ctrl-q", QuitApp, Some("NyanShell")),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavPage {
    Dashboard = 0,
    Proxies = 1,
    Profiles = 2,
    Connections = 3,
    Rules = 4,
    Logs = 5,
    Scripts = 6,
    Settings = 7,
}

impl NavPage {
    pub const PRIMARY: [NavPage; 7] = [
        NavPage::Dashboard,
        NavPage::Proxies,
        NavPage::Profiles,
        NavPage::Connections,
        NavPage::Rules,
        NavPage::Logs,
        NavPage::Scripts,
    ];

    pub fn from_cli(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "0" | "dashboard" => Some(Self::Dashboard),
            "1" | "proxies" => Some(Self::Proxies),
            "2" | "profiles" => Some(Self::Profiles),
            "3" | "connections" => Some(Self::Connections),
            "4" | "rules" => Some(Self::Rules),
            "5" | "logs" => Some(Self::Logs),
            "6" | "scripts" => Some(Self::Scripts),
            "7" | "settings" => Some(Self::Settings),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "仪表盘",
            Self::Proxies => "代理",
            Self::Profiles => "配置",
            Self::Connections => "连接",
            Self::Rules => "规则",
            Self::Logs => "日志",
            Self::Scripts => "脚本",
            Self::Settings => "设置",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Dashboard => IconName::LayoutDashboard,
            Self::Proxies => IconName::ArrowLeftRight,
            Self::Profiles => IconName::Layers,
            Self::Connections => IconName::Network,
            Self::Rules => IconName::ListFilter,
            Self::Logs => IconName::Terminal,
            Self::Scripts => IconName::Code,
            Self::Settings => IconName::Settings,
        }
    }
}

enum ActiveEditor {
    Config(Entity<ConfigEditorView>),
    Script(Entity<ScriptEditorView>),
}

enum PendingEditor {
    Config(String),
    Script(String),
}

struct PendingScriptDiff {
    script_name: String,
    before_sha: String,
    after_sha: String,
    before_code: String,
    after_code: String,
}

pub struct MainWindow {
    app: Entity<AppState>,
    active_page: NavPage,
    editor: Option<ActiveEditor>,
    editor_sub: Option<Subscription>,
    pending_editor: Option<PendingEditor>,
    pending_notifications: Vec<(LogLevel, String)>,
    pending_update_dialog: Option<nyanq_core::types::UpdateInfo>,
    pending_script_diff: Option<PendingScriptDiff>,

    dashboard: Entity<DashboardView>,
    proxies: Entity<ProxiesView>,
    profiles: Entity<ProfilesView>,
    connections: Entity<ConnectionsView>,
    rules: Entity<RulesView>,
    logs: Entity<LogsView>,
    scripts: Entity<ScriptsView>,
    settings: Entity<SettingsView>,

    tray: Option<TrayController>,
    single_instance: Option<Arc<SingleInstanceGuard>>,
    force_quit: bool,
    focus_handle: FocusHandle,
    _tray_task: Task<()>,
    _subs: Vec<Subscription>,
}

impl Focusable for MainWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MainWindow {
    pub fn new(
        app: Entity<AppState>,
        initial_page: NavPage,
        enable_tray: bool,
        single_instance: Option<Arc<SingleInstanceGuard>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dashboard = cx.new(|cx| DashboardView::new(app.clone(), cx));
        let proxies = cx.new(|cx| ProxiesView::new(app.clone(), cx));
        let profiles = cx.new(|cx| ProfilesView::new(app.clone(), cx));
        let connections = cx.new(|cx| ConnectionsView::new(app.clone(), window, cx));
        let rules = cx.new(|cx| RulesView::new(app.clone(), window, cx));
        let logs = cx.new(|cx| LogsView::new(app.clone(), cx));
        let scripts = cx.new(|cx| ScriptsView::new(app.clone(), cx));
        let settings = cx.new(|cx| SettingsView::new(app.clone(), window, cx));

        let mut subs = Vec::new();
        subs.push(cx.observe(&app, |this, app, cx| {
            this.sync_tray(app.read(cx));
            cx.notify();
        }));
        subs.push(cx.subscribe(&app, |this, _, ev: &AppEvent, cx| {
            match ev {
                AppEvent::Notify { level, message } => {
                    this.pending_notifications.push((*level, message.clone()));
                    cx.notify();
                }
                AppEvent::ThemeChanged(mode) => {
                    apply_app_theme(mode, None, cx);
                }
                AppEvent::UpdateAvailable(info) => {
                    if this.editor.is_none() {
                        this.pending_update_dialog = Some(info.clone());
                        cx.notify();
                    }
                }
                AppEvent::ScriptRemoteUpdated {
                    script_name,
                    before_sha,
                    after_sha,
                    before_code,
                    after_code,
                } => {
                    this.pending_script_diff = Some(PendingScriptDiff {
                        script_name: script_name.clone(),
                        before_sha: before_sha.clone(),
                        after_sha: after_sha.clone(),
                        before_code: before_code.clone(),
                        after_code: after_code.clone(),
                    });
                    cx.notify();
                }
                AppEvent::RequestOpenEditorConfig(pid) => {
                    this.pending_editor = Some(PendingEditor::Config(pid.clone()));
                    cx.notify();
                }
                AppEvent::RequestOpenEditorScript(sid) => {
                    this.pending_editor = Some(PendingEditor::Script(sid.clone()));
                    cx.notify();
                }
            }
        }));
        subs.push(cx.subscribe(&dashboard, |this, _, ev: &DashboardEvent, cx| {
            let DashboardEvent::Navigate(page) = *ev;
            this.active_page = page;
            cx.notify();
        }));
        subs.push(cx.subscribe(&profiles, |this, _, ev: &ProfilesEvent, cx| {
            match ev {
                ProfilesEvent::OpenConfigEditor(pid) => {
                    this.pending_editor = Some(PendingEditor::Config(pid.clone()));
                    cx.notify();
                }
                ProfilesEvent::OpenScriptEditor(sid) => {
                    this.pending_editor = Some(PendingEditor::Script(sid.clone()));
                    cx.notify();
                }
            }
        }));
        subs.push(cx.subscribe(&scripts, |this, _, ev: &ScriptsEvent, cx| {
            let ScriptsEvent::OpenScriptEditor(sid) = ev;
            this.pending_editor = Some(PendingEditor::Script(sid.clone()));
            cx.notify();
        }));

        // Track window foreground / background visibility for power-saving polling
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.app.update(cx, |s, cx| s.set_window_visible(active, cx));
        }));

        // Intercept OS window close button (X / Alt+F4): close-to-tray or unsaved guard + clean shutdown
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(entity) = weak_close.upgrade() else {
                return true;
            };
            let (force_quit, demo, close_to_tray, has_tray, editor_dirty) = {
                let this = entity.read(cx);
                let st = this.app.read(cx);
                let dirty = match &this.editor {
                    Some(ActiveEditor::Config(v)) => v.read(cx).is_dirty(),
                    Some(ActiveEditor::Script(v)) => v.read(cx).is_dirty(),
                    None => false,
                };
                (
                    this.force_quit,
                    st.demo,
                    st.settings.close_to_tray,
                    this.tray.is_some(),
                    dirty,
                )
            };

            if !force_quit && !demo && close_to_tray && has_tray {
                // Hide window into tray and pause foreground polling
                entity.update(cx, |this, cx| {
                    this.app.update(cx, |s, cx| s.set_window_visible(false, cx));
                });
                window.minimize_window();
                return false;
            }

            if !force_quit && editor_dirty {
                let ent_c = entity.clone();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let e_ok = ent_c.clone();
                    alert
                        .confirm()
                        .title("放弃未保存的修改并退出？")
                        .description("编辑器中有尚未保存的更改，确认退出将丢弃这些修改。")
                        .ok_text("退出 Nyan-Q")
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("取消")
                        .on_ok(move |_, window, cx| {
                            e_ok.update(cx, |this, cx| this.perform_quit(window, cx));
                            true
                        })
                });
                return false;
            }

            entity.update(cx, |this, cx| {
                this.persist_window_bounds(window, cx);
                this.app.update(cx, |s, _| s.shutdown());
            });
            true
        });

        let tray = if enable_tray {
            let s = app.read(cx);
            TrayController::create(
                s.tray_status(),
                &s.settings.mode,
                s.settings.system_proxy_enabled,
                s.settings.tun_enabled,
            )
            .ok()
        } else {
            None
        };

        // 100ms polling loop for Windows system tray menu clicks + single-instance wake pipe
        let tray_task = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let alive = cx
                .update(|window, cx| {
                    this.update(cx, |view, cx| {
                        view.poll_external_events(window, cx);
                    })
                    .is_ok()
                })
                .unwrap_or(false);
            if !alive {
                break;
            }
        });

        Self {
            app,
            active_page: initial_page,
            editor: None,
            editor_sub: None,
            pending_editor: None,
            pending_notifications: Vec::new(),
            pending_update_dialog: None,
            pending_script_diff: None,
            dashboard,
            proxies,
            profiles,
            connections,
            rules,
            logs,
            scripts,
            settings,
            tray,
            single_instance,
            force_quit: false,
            focus_handle: cx.focus_handle(),
            _tray_task: tray_task,
            _subs: subs,
        }
    }

    pub fn active_page(&self) -> NavPage {
        self.active_page
    }

    pub fn set_page(&mut self, page: NavPage, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        self.active_page = page;
        cx.notify();
    }

    fn sync_tray(&mut self, s: &AppState) {
        if let Some(tray) = &mut self.tray {
            tray.update_state(
                s.tray_status(),
                &s.settings.mode,
                s.settings.system_proxy_enabled,
                s.settings.tun_enabled,
                &s.tray_tooltip(),
            );
        }
    }

    fn poll_external_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(guard) = &self.single_instance
            && guard.take_wake_request()
        {
            window.activate_window();
            self.app.update(cx, |s, cx| s.set_window_visible(true, cx));
        }

        let actions = self
            .tray
            .as_ref()
            .map(|t| t.poll_actions())
            .unwrap_or_default();
        for action in actions {
            match action {
                TrayAction::ShowWindow => {
                    window.activate_window();
                    self.app.update(cx, |s, cx| s.set_window_visible(true, cx));
                }
                TrayAction::SetMode(mode) => {
                    self.app.update(cx, |s, cx| s.set_mode(&mode, cx));
                }
                TrayAction::ToggleSystemProxy(enabled) => {
                    self.app.update(cx, |s, cx| s.set_system_proxy(enabled, cx));
                }
                TrayAction::ToggleTun(enabled) => {
                    self.app.update(cx, |s, cx| s.set_tun_enabled(enabled, cx));
                }
                TrayAction::Quit => {
                    self.perform_quit(window, cx);
                }
            }
        }
    }

    fn persist_window_bounds(&self, window: &Window, cx: &App) {
        if self.app.read(cx).demo {
            return;
        }
        let b = window.bounds();
        let w = f32::from(b.size.width);
        let h = f32::from(b.size.height);
        if w >= 800.0 && h >= 500.0 {
            let _ = SettingsStore::default_store().save_window_bounds(
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                w,
                h,
            );
        }
    }

    fn perform_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.force_quit = true;
        self.persist_window_bounds(window, cx);
        self.app.update(cx, |s, _| s.shutdown());
        cx.quit();
    }

    fn open_config_editor(&mut self, profile_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| ConfigEditorView::new(self.app.clone(), profile_id, window, cx));
        let sub = cx.subscribe(&view, |this, _, _: &EditorEvent, cx| {
            this.editor = None;
            this.editor_sub = None;
            cx.notify();
        });
        self.editor = Some(ActiveEditor::Config(view));
        self.editor_sub = Some(sub);
        cx.notify();
    }

    fn open_script_editor(&mut self, script_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| ScriptEditorView::new(self.app.clone(), script_id, window, cx));
        let sub = cx.subscribe(&view, |this, _, _: &EditorEvent, cx| {
            this.editor = None;
            this.editor_sub = None;
            cx.notify();
        });
        self.editor = Some(ActiveEditor::Script(view));
        self.editor_sub = Some(sub);
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.app.read(cx);
        let theme = cx.theme();
        let core_state = state.core_state;
        let core_ver = state.core_version.clone();
        let connected_secs = state.connected_secs;
        let active_profile_name = state
            .profiles
            .active_profile()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "未选择配置".to_string());
        let visible_update = state.has_visible_update().cloned();

        let (dot_color, status_label) = match core_state {
            CoreState::Running => (theme.success, "已保护"),
            CoreState::Starting => (theme.warning, "正在连接…"),
            CoreState::Stopping => (theme.warning, "正在停止…"),
            CoreState::Failed => (theme.danger, "连接异常"),
            CoreState::Stopped => (theme.muted_foreground, "当前配置"),
        };

        let status_sub = if core_state == CoreState::Running {
            format!("已连接 {}", format_duration(connected_secs))
        } else {
            core_state.label_zh().to_string()
        };

        let app_toggle_core = self.app.clone();
        let status_card = v_flex()
            .id("sidebar-core-status-card")
            .w_full()
            .p_3()
            .gap_1()
            .rounded(theme.radius)
            .bg(theme.group_box)
            .border_1()
            .border_color(theme.border)
            .cursor_pointer()
            .hover(|s| s.border_color(theme.primary.opacity(0.65)))
            .on_click(move |_, _, cx| {
                app_toggle_core.update(cx, |s, cx| {
                    if s.core_state == CoreState::Running {
                        s.stop_core(false, cx);
                    } else if matches!(s.core_state, CoreState::Stopped | CoreState::Failed) {
                        s.start_core(cx);
                    }
                });
            })
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(status_dot(dot_color))
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(dot_color)
                                    .child(status_label),
                            ),
                    )
                    .child(
                        Icon::new(IconName::Power)
                            .xsmall()
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .text_color(theme.foreground)
                    .truncate()
                    .child(active_profile_name),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status_sub),
            );

        let nav_button = |page: NavPage, cx: &mut Context<Self>| {
            let active = self.active_page == page;
            let theme = cx.theme();
            let nav_id = match page {
                NavPage::Dashboard => "nav-dashboard",
                NavPage::Proxies => "nav-proxies",
                NavPage::Profiles => "nav-profiles",
                NavPage::Connections => "nav-connections",
                NavPage::Rules => "nav-rules",
                NavPage::Logs => "nav-logs",
                NavPage::Scripts => "nav-scripts",
                NavPage::Settings => "nav-settings",
            };
            h_flex()
                .id(nav_id)
                .test_support()
                .w_full()
                .items_center()
                .gap_2p5()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .cursor_pointer()
                .text_sm()
                .when(active, |el| {
                    el.bg(theme.sidebar_accent)
                        .text_color(theme.sidebar_accent_foreground)
                        .font_semibold()
                })
                .when(!active, |el| {
                    el.text_color(theme.sidebar_foreground)
                        .hover(|s| s.bg(theme.muted.opacity(0.6)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_page = page;
                    cx.notify();
                }))
                .child(Icon::new(page.icon()).small())
                .child(page.label())
        };

        let mut primary_navs = Vec::with_capacity(NavPage::PRIMARY.len());
        for p in NavPage::PRIMARY {
            primary_navs.push(nav_button(p, cx).into_any_element());
        }
        let settings_nav = nav_button(NavPage::Settings, cx);

        let app_upd = self.app.clone();
        let footer_ver = if core_ver.is_empty() {
            format!("Nyan-Q {}", nyanq_core::VERSION)
        } else {
            format!("Nyan-Q {} · {}", nyanq_core::VERSION, core_ver)
        };

        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let muted_fg = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;

        v_flex()
            .w(rems(14.5))
            .flex_shrink_0()
            .h_full()
            .bg(sidebar_bg)
            .border_r_1()
            .border_color(sidebar_border)
            .p_3()
            .gap_2()
            .child(
                div()
                    .px_3()
                    .pt_1()
                    .pb_0p5()
                    .text_xs()
                    .font_medium()
                    .text_color(muted_fg)
                    .child("工作区"),
            )
            .child(v_flex().gap_1().children(primary_navs))
            .child(div().flex_1())
            .child(settings_nav)
            .child(hairline(cx))
            .child(status_card)
            .when_some(visible_update, |el, upd| {
                let v = upd.version.clone();
                el.child(
                    Button::new("sidebar-update-banner")
                        .primary()
                        .small()
                        .w_full()
                        .icon(IconName::Download)
                        .label(format!("发现新版本 v{v}"))
                        .on_click(move |_, window, cx| {
                            open_update_dialog(app_upd.clone(), upd.clone(), window, cx);
                        }),
                )
            })
            .child(
                div()
                    .id("sidebar-footer-version")
                    .px_2()
                    .pt_1()
                    .text_xs()
                    .text_color(muted_fg)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(fg))
                    .on_click(|_, _, cx| cx.open_url(nyanq_core::REPOSITORY_URL))
                    .child(footer_ver),
            )
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(pending) = self.pending_editor.take() {
            match pending {
                PendingEditor::Config(pid) => self.open_config_editor(pid, window, cx),
                PendingEditor::Script(sid) => self.open_script_editor(sid, window, cx),
            }
        }
        if !self.pending_notifications.is_empty() {
            let notes = std::mem::take(&mut self.pending_notifications);
            for (level, message) in notes {
                let note = match level {
                    LogLevel::Error => Notification::error(message),
                    LogLevel::Warning => Notification::warning(message),
                    LogLevel::Info | LogLevel::Debug => Notification::info(message),
                };
                window.push_notification(note, cx);
            }
        }
        if let Some(info) = self.pending_update_dialog.take() {
            open_update_dialog(self.app.clone(), info, window, cx);
        }
        if let Some(diff) = self.pending_script_diff.take() {
            open_script_update_diff_dialog(
                diff.script_name,
                diff.before_sha,
                diff.after_sha,
                diff.before_code,
                diff.after_code,
                window,
                cx,
            );
        }

        let title_bar = TitleBar::new().child(
            h_flex()
                .items_center()
                .gap_2()
                .child(img("app/app.png").size_4().rounded_sm())
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child("Nyan-Q"),
                ),
        );

        let body = if let Some(ed) = &self.editor {
            match ed {
                ActiveEditor::Config(v) => v.clone().into_any_element(),
                ActiveEditor::Script(v) => v.clone().into_any_element(),
            }
        } else {
            let page_el = match self.active_page {
                NavPage::Dashboard => self.dashboard.clone().into_any_element(),
                NavPage::Proxies => self.proxies.clone().into_any_element(),
                NavPage::Profiles => self.profiles.clone().into_any_element(),
                NavPage::Connections => self.connections.clone().into_any_element(),
                NavPage::Rules => self.rules.clone().into_any_element(),
                NavPage::Logs => self.logs.clone().into_any_element(),
                NavPage::Scripts => self.scripts.clone().into_any_element(),
                NavPage::Settings => self.settings.clone().into_any_element(),
            };

            h_flex()
                .size_full()
                .items_stretch()
                .child(self.render_sidebar(cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .bg(cx.theme().background)
                        .child(page_el),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context("NyanShell")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NavDashboard, _, cx| {
                this.set_page(NavPage::Dashboard, cx);
            }))
            .on_action(cx.listener(|this, _: &NavProxies, _, cx| {
                this.set_page(NavPage::Proxies, cx);
            }))
            .on_action(cx.listener(|this, _: &NavProfiles, _, cx| {
                this.set_page(NavPage::Profiles, cx);
            }))
            .on_action(cx.listener(|this, _: &NavConnections, _, cx| {
                this.set_page(NavPage::Connections, cx);
            }))
            .on_action(cx.listener(|this, _: &NavRules, _, cx| {
                this.set_page(NavPage::Rules, cx);
            }))
            .on_action(cx.listener(|this, _: &NavLogs, _, cx| {
                this.set_page(NavPage::Logs, cx);
            }))
            .on_action(cx.listener(|this, _: &NavScripts, _, cx| {
                this.set_page(NavPage::Scripts, cx);
            }))
            .on_action(cx.listener(|this, _: &NavSettings, _, cx| {
                this.set_page(NavPage::Settings, cx);
            }))
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                this.perform_quit(window, cx);
            }))
            .child(title_bar)
            .child(div().flex_1().min_h_0().w_full().child(body))
    }
}
