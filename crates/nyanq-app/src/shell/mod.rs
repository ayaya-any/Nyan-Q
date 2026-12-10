use crate::assets::app_icon_source;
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
use crate::theme::{apply_app_theme, nyan_palette};
use crate::tray::{TrayAction, TrayController};
use crate::ui::hairline;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, StyledExt as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, WindowControlArea, actions, div, img,
    prelude::FluentBuilder as _, px, rems,
};
use nyanq_core::formatters::format_duration;
use nyanq_core::settings::SettingsStore;
use nyanq_core::types::{CoreState, LogLevel};
use std::sync::Arc;
use std::time::Duration;

#[cfg(windows)]
fn set_window_shown(window: &Window, shown: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindowAsync};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let command = if shown { SW_SHOW } else { SW_HIDE };
    // SAFETY: The handle comes from the live window on the UI thread.
    unsafe { ShowWindowAsync(handle.hwnd.get() as HWND, command) != 0 }
}

#[cfg(not(windows))]
fn set_window_shown(window: &Window, shown: bool) -> bool {
    if !shown {
        window.minimize_window();
    }
    true
}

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
    hidden_to_tray: bool,
    quit_confirmation_open: bool,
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
        let logs = cx.new(|cx| LogsView::new(app.clone(), window, cx));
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
            let active = !this.hidden_to_tray && window.is_window_active();
            this.app.update(cx, |s, cx| s.set_window_visible(active, cx));
        }));

        // Intercept OS window close button (X / Alt+F4): close-to-tray or unsaved guard + clean shutdown
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(entity) = weak_close.upgrade() else {
                return true;
            };
            let hide_to_tray = {
                let this = entity.read(cx);
                let st = this.app.read(cx);
                if st.shutdown_in_progress() || this.quit_confirmation_open {
                    return false;
                }
                !st.demo && st.settings.close_to_tray && this.tray.is_some()
            };

            entity.update(cx, |this, cx| {
                if hide_to_tray {
                    if set_window_shown(window, false) {
                        this.hidden_to_tray = true;
                        this.app.update(cx, |s, cx| s.set_window_visible(false, cx));
                    } else {
                        this.app.update(cx, |s, cx| {
                            s.emit_notify(LogLevel::Error, "无法将主窗口隐藏到托盘", cx);
                        });
                    }
                } else {
                    this.request_quit(window, cx);
                }
            });
            false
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
            hidden_to_tray: false,
            quit_confirmation_open: false,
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
            self.show_main_window(window, cx);
        }

        let actions = self
            .tray
            .as_ref()
            .map(|t| t.poll_actions())
            .unwrap_or_default();
        for action in actions {
            self.handle_tray_action(action, window, cx);
        }
    }

    fn handle_tray_action(&mut self, action: TrayAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            TrayAction::ShowWindow => self.show_main_window(window, cx),
            #[cfg(windows)]
            TrayAction::OpenMenu { x, y } => {
                if let Some(tray) = &self.tray {
                    let settings = self.app.read(cx).settings.clone();
                    let owner = cx.weak_entity();
                    let window = window.window_handle();
                    tray.show_menu((x, y), &settings, cx, move |action, cx| {
                        let _ = window.update(cx, |_, window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                view.handle_tray_action(action, window, cx);
                            });
                        });
                    });
                }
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
            TrayAction::Quit => self.request_quit(window, cx),
        }
    }

    fn show_main_window(&mut self, window: &Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if let Some(tray) = &self.tray {
            tray.dismiss_menu(cx);
        }
        // A window created hidden is shown by GPUI when it applies the initial placement.
        if self.hidden_to_tray {
            if !set_window_shown(window, true) {
                tracing::warn!("failed to reopen the main window from the tray");
                return;
            }
            self.hidden_to_tray = false;
        }
        window.activate_window();
        self.app.update(cx, |s, cx| s.set_window_visible(true, cx));
    }

    fn persist_window_bounds(&self, window: &Window, cx: &App) {
        if self.app.read(cx).demo {
            return;
        }
        let b = if window.is_maximized() || window.is_fullscreen() {
            window.window_bounds().get_bounds()
        } else {
            window.bounds()
        };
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

    fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app.read(cx).shutdown_in_progress() || self.quit_confirmation_open {
            return;
        }
        let dirty = match &self.editor {
            Some(ActiveEditor::Config(view)) => view.read(cx).is_dirty(),
            Some(ActiveEditor::Script(view)) => view.read(cx).is_dirty(),
            None => false,
        };
        if !dirty {
            self.perform_quit(window, cx);
            return;
        }

        if self.hidden_to_tray {
            self.show_main_window(window, cx);
            if self.hidden_to_tray {
                return;
            }
        }
        self.quit_confirmation_open = true;
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let confirm = owner.clone();
            let close = owner.clone();
            alert
                .confirm()
                .title("放弃未保存的修改并退出？")
                .description("编辑器中有尚未保存的更改，确认退出将丢弃这些修改。")
                .ok_text("退出 Nyan-Q")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("取消")
                .on_ok(move |_, window, cx| {
                    let _ = confirm.update(cx, |this, cx| this.perform_quit(window, cx));
                    true
                })
                .on_close(move |_, _, cx| {
                    let _ = close.update(cx, |this, _| this.quit_confirmation_open = false);
                })
        });
    }

    fn perform_quit(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.persist_window_bounds(window, cx);
        self.app.update(cx, |s, cx| s.request_quit(None, cx));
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
        let p = nyan_palette(cx);
        let radius = cx.theme().radius;
        let core_state = state.core_state;
        let core_ver = state.core_version.clone();
        let connected_secs = state.connected_secs;
        let active_profile_name = state
            .profiles
            .active_profile()
            .map(|pr| pr.name.clone())
            .unwrap_or_else(|| "尚未导入配置".to_string());
        let visible_update = state.has_visible_update().cloned();

        let (dot_color, status_label) = match core_state {
            CoreState::Running => (p.success, "已保护"),
            CoreState::Starting => (p.warning, "正在连接"),
            CoreState::Stopping => (p.warning, "正在断开"),
            CoreState::Failed => (p.error, "连接异常"),
            CoreState::Stopped => (p.on_surface_variant, "当前配置"),
        };

        let status_sub = match core_state {
            CoreState::Running => format!("已连接 · {}", format_duration(connected_secs)),
            CoreState::Starting => "正在启动 Mihomo 内核".to_string(),
            CoreState::Failed => "请查看日志排查原因".to_string(),
            _ => "尚未连接".to_string(),
        };

        let status_card = v_flex()
            .id("sidebar-core-status-card")
            .w_full()
            .min_h(rems(5.125))
            .px(px(13.))
            .py(px(11.))
            .gap(px(5.))
            .justify_center()
            .rounded(px(16.))
            .bg(p.surface_container)
            .border_1()
            .border_color(p.outline_variant)
            .cursor_pointer()
            .hover(move |s| s.bg(p.surface_container_high))
            .on_click(cx.listener(|this, _, _, cx| {
                this.active_page = NavPage::Profiles;
                cx.notify();
            }))
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .text_size(rems(0.6875))
                            .line_height(px(13.))
                            .text_color(p.on_surface_variant)
                            .child(status_label),
                    ),
            )
            .child(
                div()
                    .text_size(rems(0.8125))
                    .line_height(px(16.))
                    .font_semibold()
                    .text_color(p.on_surface)
                    .truncate()
                    .child(active_profile_name),
            )
            .child(
                div()
                    .text_size(rems(0.6875))
                    .line_height(px(13.))
                    .text_color(p.on_surface_variant)
                    .truncate()
                    .child(status_sub),
            );

        let nav_button = |page: NavPage, cx: &mut Context<Self>| {
            let active = self.active_page == page;
            let p = nyan_palette(cx);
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
                .h(rems(2.75))
                .items_center()
                .gap_3p5()
                .px_3p5()
                .rounded(radius)
                .cursor_pointer()
                .text_size(rems(0.8125))
                .when(active, |el| {
                    el.bg(p.primary_container)
                        .text_color(p.on_primary_container)
                        .font_semibold()
                })
                .when(!active, |el| {
                    el.text_color(p.on_surface_variant).hover(move |s| {
                        s.bg(p.surface_container_high).text_color(p.on_surface)
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_page = page;
                    cx.notify();
                }))
                .child(Icon::new(page.icon()).size(rems(1.1875)))
                .child(page.label())
        };

        let mut primary_navs = Vec::with_capacity(NavPage::PRIMARY.len());
        for pg in NavPage::PRIMARY {
            primary_navs.push(nav_button(pg, cx).into_any_element());
        }
        let settings_nav = nav_button(NavPage::Settings, cx);

        let app_upd = self.app.clone();
        let footer_ver = if core_ver.is_empty() {
            format!("Nyan-Q {}", nyanq_core::VERSION)
        } else {
            format!("Nyan-Q {} · {}", nyanq_core::VERSION, core_ver)
        };

        v_flex()
            .w(rems(14.5))
            .flex_shrink_0()
            .h_full()
            .bg(p.surface)
            .border_r_1()
            .border_color(p.outline_variant)
            .pl_4()
            .pr(px(15.))
            .pt_3()
            .pb(px(18.))
            .gap_1()
            .child(
                div()
                    .px_2p5()
                    .pt_0p5()
                    .pb(px(5.))
                    .text_size(rems(0.6875))
                    .line_height(px(13.))
                    .text_color(p.on_surface_variant)
                    .child("工作区"),
            )
            .child(v_flex().gap_1().children(primary_navs))
            .child(div().flex_1())
            .child(settings_nav)
            .child(div().py_2p5().child(hairline(cx)))
            .child(status_card)
            .when_some(visible_update, |el, upd| {
                let v = upd.version.clone();
                el.child(
                    div().pt_1p5().child(
                        Button::new("sidebar-update-banner")
                            .secondary()
                            .h_8()
                            .w_full()
                            .icon(IconName::Download)
                            .label(format!("发现新版本 v{v}"))
                            .on_click(move |_, window, cx| {
                                open_update_dialog(app_upd.clone(), upd.clone(), window, cx);
                            }),
                    ),
                )
            })
            .child(
                div()
                    .id("sidebar-footer-version")
                    .w_full()
                    .flex()
                    .justify_center()
                    .text_size(rems(0.6875))
                    .line_height(px(13.))
                    .text_color(p.on_surface_variant)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(p.on_surface))
                    .on_click(|_, _, cx| cx.open_url(nyanq_core::REPOSITORY_URL))
                    .child(footer_ver),
            )
    }

    fn render_title_bar(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let p = nyan_palette(cx);
        let is_max = window.is_maximized();
        let hover_neutral = p.on_surface.opacity(0.09);
        let active_neutral = p.on_surface.opacity(0.15);
        let close_hover_bg = p.error.opacity(0.14);
        let close_active_bg = p.error.opacity(0.22);

        let win_btn =
            |id: &'static str, icon: IconName, area: WindowControlArea, label: &'static str| {
                let danger = area == WindowControlArea::Close;
                let glyph_size = if area == WindowControlArea::Max {
                    16.
                } else {
                    18.
                };
                div()
                    .id(id)
                    .test_support()
                    .w(px(34.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .text_color(p.on_surface_variant)
                    // Keep the containing TitleBar's drag hitbox out of the native hit test.
                    .occlude()
                    .window_control_area(area)
                    .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                    .when(!danger, |el| {
                        el.hover(move |s| s.bg(hover_neutral).text_color(p.on_surface))
                            .active(move |s| s.bg(active_neutral).text_color(p.on_surface))
                    })
                    .when(danger, |el| {
                        el.hover(move |s| s.bg(close_hover_bg).text_color(p.error))
                            .active(move |s| s.bg(close_active_bg).text_color(p.error))
                    })
                    .child(Icon::new(icon).size(px(glyph_size)))
            };

        TitleBar::new()
            .window_controls(false)
            .h(px(50.))
            .bg(p.surface)
            .border_color(p.outline_variant)
            .pl_5()
            .pr_2p5()
            .child(
                h_flex()
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                img(app_icon_source(34.0, window.scale_factor()))
                                    .w(px(34.))
                                    .h(px(34.)),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.9375))
                                    .font_bold()
                                    .text_color(p.on_surface)
                                    .child("Nyan-Q"),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2p5()
                            .child(win_btn(
                                "window-minimize",
                                IconName::WindowMinimize,
                                WindowControlArea::Min,
                                "最小化",
                            ))
                            .child(win_btn(
                                "window-maximize",
                                if is_max {
                                    IconName::WindowRestore
                                } else {
                                    IconName::WindowMaximize
                                },
                                WindowControlArea::Max,
                                if is_max { "还原" } else { "最大化" },
                            ))
                            .child(win_btn(
                                "window-close",
                                IconName::WindowClose,
                                WindowControlArea::Close,
                                "关闭",
                            )),
                    ),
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

        let p = nyan_palette(cx);
        let title_bar = self.render_title_bar(window, cx);

        let body = if let Some(ed) = &self.editor {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(p.background)
                .child(match ed {
                    ActiveEditor::Config(v) => v.clone().into_any_element(),
                    ActiveEditor::Script(v) => v.clone().into_any_element(),
                })
                .into_any_element()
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
                .flex_1()
                .min_h_0()
                .w_full()
                .items_stretch()
                .bg(p.surface)
                .child(self.render_sidebar(cx))
                .child(
                    // Material 3 ContentBackdrop: 20px top-left nested workspace corner
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .h_full()
                        .bg(p.background)
                        .rounded_tl(px(20.))
                        .overflow_hidden()
                        .child(page_el),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .bg(p.surface)
            .text_color(p.on_surface)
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
                this.request_quit(window, cx);
            }))
            .child(title_bar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, TestAppContext, WindowBounds, WindowOptions, point, size};
    use nyanq_core::paths::AppPaths;

    #[gpui_kit::test]
    async fn tray_and_shortcut_quit_keep_unsaved_yaml_and_script_on_cancel(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        AppPaths::set_data_dir_override(directory.path());
        cx.update(|cx| crate::init_nyanq("dark", cx));
        let app = cx.new(|cx| AppState::new(true, false, cx));
        let app_for_window = app.clone();
        let (window, view) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.), px(0.)),
                            size(px(1200.), px(800.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| {
                        cx.new(|cx| {
                            MainWindow::new(
                                app_for_window,
                                NavPage::Dashboard,
                                false,
                                None,
                                window,
                                cx,
                            )
                        })
                    },
                )
            })
            .await
            .unwrap();

        for (script, save_id) in [(false, "cfg-ed-save"), (true, "scr-ed-save")] {
            cx.update_window(window, |_, window, cx| {
                view.update(cx, |view, cx| {
                    if script {
                        let id = app.read(cx).scripts.scripts()[0].id.clone();
                        view.open_script_editor(id, window, cx);
                    } else {
                        let id = app.read(cx).profiles.active_id().to_string();
                        view.open_config_editor(id, window, cx);
                    }
                });
                window.render_frame(cx);
                let code = point(px(520.), px(180.));
                window.drag(code, code, cx);
                window.input("draft", cx);
            })
            .unwrap();

            for tray in [false, true] {
                cx.update_window(window, |_, window, cx| {
                    window.render_frame(cx);
                    assert_ne!(window.find(save_id).disabled(), Some(true));
                    if tray {
                        view.update(cx, |view, cx| {
                            view.handle_tray_action(TrayAction::Quit, window, cx)
                        });
                    } else {
                        window.press("ctrl-q", cx);
                    }
                    assert!(
                        window.has_active_dialog(cx),
                        "quit must confirm unsaved changes"
                    );
                    assert!(!app.read(cx).shutdown_in_progress());
                    view.update(cx, |view, cx| {
                        view.handle_tray_action(TrayAction::Quit, window, cx)
                    });
                    window.render_frame(cx);
                    window.press("escape", cx);
                    assert!(!window.has_active_dialog(cx));
                    assert!(!app.read(cx).shutdown_in_progress());
                    assert_ne!(window.find(save_id).disabled(), Some(true));
                })
                .unwrap();
            }
        }
        AppPaths::clear_data_dir_override();
    }
}
