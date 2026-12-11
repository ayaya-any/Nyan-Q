use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, Modifiers, Render, ScrollDelta, ScrollEvent,
    TestAppContext, TouchPhase, VisualTestContext, Window, WindowBounds, WindowOptions, point, px,
    size,
};
use nyanq_app::connections::ConnectionsView;
use nyanq_app::init_nyanq;
use nyanq_app::rules::RulesView;
use nyanq_app::shell::{MainWindow, NavPage};
use nyanq_app::state::AppState;
use nyanq_core::types::LogLevel;
mod common;

use common::TestDataDir;
use std::cell::Cell;
use std::rc::Rc;

async fn open_test_window(
    cx: &mut TestAppContext,
    demo: bool,
) -> (
    TestDataDir,
    gpui_kit::AnyWindowHandle,
    Entity<AppState>,
    Entity<MainWindow>,
) {
    let tmp = TestDataDir::new();
    nyanq_core::paths::AppPaths::ensure_directories().expect("ensure dirs");

    cx.update(|cx| init_nyanq("dark", cx));
    let app_state = cx.new(|cx| AppState::new(demo, true, cx));
    let app_for_win = app_state.clone();

    let (handle, main_view) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1360.), px(860.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        MainWindow::new(app_for_win, NavPage::Dashboard, false, None, window, cx)
                    })
                },
            )
        })
        .await
        .expect("open test window");

    (tmp, handle, app_state, main_view)
}

#[gpui_kit::test]
async fn failed_settings_save_keeps_the_edit_available_for_retry(cx: &mut TestAppContext) {
    let (directory, handle, app, _) = open_test_window(cx, false).await;
    let settings_file = directory.path().join("settings.json");
    let invalid = b"{unfinished";
    std::fs::write(&settings_file, invalid).unwrap();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.click("settings-allow-lan", cx);
        window.click("settings-apply", cx);
        assert!(!app.read(cx).settings.allow_lan);
        assert_eq!(std::fs::read(&settings_file).unwrap(), invalid);
        assert_ne!(window.find("settings-apply").disabled(), Some(true));
        assert!(
            app.read(cx)
                .logs
                .iter()
                .any(|entry| entry.message.contains("保存设置失败"))
        );
    })
    .unwrap();

    std::fs::remove_file(&settings_file).unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.click("settings-apply", cx);
        assert!(app.read(cx).settings.allow_lan);
        assert!(settings_file.is_file());
    })
    .unwrap();
}

#[gpui_kit::test]
async fn saving_one_setting_preserves_live_proxy_and_tun_changes(cx: &mut TestAppContext) {
    let (_directory, handle, app, _) = open_test_window(cx, true).await;
    let (allow_lan, proxy, tun) = cx
        .update_window(handle, |_, window, cx| {
            let settings = &app.read(cx).settings;
            let initial = (
                settings.allow_lan,
                settings.system_proxy_enabled,
                settings.tun_enabled,
            );
            window.render_frame(cx);
            window.click("nav-settings", cx);
            window.click("settings-allow-lan", cx);
            initial
        })
        .unwrap();

    app.update(cx, |state, cx| {
        state.set_system_proxy(!proxy, cx);
        state.set_tun_enabled(!tun, cx);
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-apply", cx);
        let settings = &app.read(cx).settings;
        assert_eq!(settings.allow_lan, !allow_lan);
        assert_eq!(settings.system_proxy_enabled, !proxy);
        assert_eq!(settings.tun_enabled, !tun);
    })
    .unwrap();
}

#[gpui_kit::test]
async fn long_log_lines_can_be_copied_while_new_entries_arrive(cx: &mut TestAppContext) {
    let (_directory, handle, app, _) = open_test_window(cx, true).await;
    let message = format!("{} 日志结尾", "diagnostic ".repeat(160));
    app.update(cx, |state, cx| {
        state.clear_logs(cx);
        state.append_log(LogLevel::Error, message.clone());
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-logs", cx);
    })
    .unwrap();

    cx.update_window(handle, |_, window, cx| {
        window.click("logs-auto-scroll", cx);
        window.within("logs-content").click("input-state", cx);
        window.press("ctrl-home", cx);
        window.press("shift-end", cx);
        window.press("ctrl-c", cx);
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert!(
            copied.contains(&message),
            "initial selection copied {} bytes",
            copied.len()
        );
    })
    .unwrap();

    app.update(cx, |state, cx| {
        state.append_log(LogLevel::Info, "新到达的日志");
        cx.notify();
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();

    cx.update_window(handle, |_, window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new()));
        window.press("ctrl-c", cx);
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        assert!(
            copied.contains(&message),
            "retained selection copied {} bytes",
            copied.len()
        );
        assert!(!copied.contains("新到达的日志"));
    })
    .unwrap();
}

#[gpui_kit::test]
async fn settings_apply_stays_visible_while_sections_scroll(cx: &mut TestAppContext) {
    let (_tmp, handle, _, _) = open_test_window(cx, true).await;
    let mut visual = VisualTestContext::from_window(handle, cx);
    let (apply_top, section_top) = visual.update(|window, cx| {
        window.render_frame(cx);
        window.click("nav-settings", cx);
        window.render_frame(cx);
        (
            window.find("settings-apply").bounds().top(),
            window.find("settings-autolaunch").bounds().top(),
        )
    });

    visual.simulate_event(ScrollEvent {
        position: point(px(950.), px(575.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-440.))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });

    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.find("settings-autolaunch").bounds().top() < section_top);
        assert!(window.find("settings-apply").visible());
        assert_eq!(window.find("settings-apply").bounds().top(), apply_top);
    });
}

async fn assert_list_hover<V: Render>(
    cx: &mut TestAppContext,
    app: Entity<AppState>,
    build: fn(Entity<AppState>, &mut Window, &mut Context<V>) -> V,
) {
    let (handle, view) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1360.), px(860.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| build(app, window, cx)),
            )
        })
        .await
        .expect("open list window");
    let mut visual = VisualTestContext::from_window(handle, cx);
    let notifications = Rc::new(Cell::new(0));
    let _subscription = visual.update(|window, cx| {
        window.render_frame(cx);
        let notifications = notifications.clone();
        cx.observe(&view, move |_, _| {
            notifications.set(notifications.get() + 1)
        })
    });

    visual.simulate_mouse_move(point(px(800.), px(177.)), None, Modifiers::default());
    assert!(
        notifications.get() > 0,
        "entering a row must invalidate the list"
    );
    visual.update(|window, cx| window.render_frame(cx));

    let after_entering = notifications.get();
    visual.simulate_mouse_move(point(px(810.), px(178.)), None, Modifiers::default());
    assert_eq!(
        notifications.get(),
        after_entering,
        "movement within a row need not repaint"
    );
    visual.simulate_mouse_move(point(px(800.), px(238.)), None, Modifiers::default());
    assert!(
        notifications.get() > after_entering,
        "entering another row must invalidate the list"
    );
}

#[gpui_kit::test]
async fn rule_and_connection_rows_repaint_on_hover_without_polling(cx: &mut TestAppContext) {
    let (_tmp, _, app_state, _) = open_test_window(cx, true).await;
    assert_list_hover(cx, app_state.clone(), RulesView::new).await;
    assert_list_hover(cx, app_state, ConnectionsView::new).await;
}

#[gpui_kit::test]
fn notifications_are_bottom_centered_in_both_themes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_nyanq("dark", cx);
        for mode in ["dark", "light"] {
            nyanq_app::theme::apply_app_theme(mode, None, cx);
            let settings = &cx.theme().notification;
            assert_eq!(settings.placement, gpui_kit::Anchor::BottomCenter);
            assert_eq!(settings.margins.bottom, px(28.));
        }
    });
}

#[gpui_kit::test]
async fn navigates_all_eight_pages_and_toggles_dashboard_switches(cx: &mut TestAppContext) {
    let (_tmp, handle, app_state, main_view) = open_test_window(cx, true).await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(main_view.read(cx).active_page(), NavPage::Dashboard);
        assert!(
            window.find("nav-settings").bounds().top() > window.viewport_size().height - px(220.),
            "settings should stay with the footer at the bottom of the sidebar"
        );

        // Toggle system proxy switch through the real UI
        let initial_sys = app_state.read(cx).settings.system_proxy_enabled;
        window.click("dash-toggle-sysproxy", cx);
        assert_eq!(
            app_state.read(cx).settings.system_proxy_enabled,
            !initial_sys
        );

        // Navigate across every single page via real sidebar clicks
        for (nav_id, expected_page) in [
            ("nav-proxies", NavPage::Proxies),
            ("nav-profiles", NavPage::Profiles),
            ("nav-connections", NavPage::Connections),
            ("nav-rules", NavPage::Rules),
            ("nav-logs", NavPage::Logs),
            ("nav-scripts", NavPage::Scripts),
            ("nav-settings", NavPage::Settings),
            ("nav-dashboard", NavPage::Dashboard),
        ] {
            window.click(nav_id, cx);
            assert_eq!(main_view.read(cx).active_page(), expected_page);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
async fn profile_import_dialog_validates_invalid_url_and_closes(cx: &mut TestAppContext) {
    let (_tmp, handle, app_state, _main_view) = open_test_window(cx, true).await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-profiles", cx);
        assert!(!window.has_active_dialog(cx));

        // Open the Import Subscription modal
        window.click("profiles-import-url", cx);
        assert!(window.has_active_dialog(cx));

        // Negative case: submitting empty URL must keep dialog open and not import anything
        let before_count = app_state.read(cx).profiles.profiles().len();
        window.click("profile-dialog-submit", cx);
        assert!(window.has_active_dialog(cx));
        assert_eq!(app_state.read(cx).profiles.profiles().len(), before_count);

        // Cancel closes the dialog
        window.click("profile-dialog-cancel", cx);
        assert!(!window.has_active_dialog(cx));
    })
    .unwrap();
}

#[gpui_kit::test]
async fn switches_theme_and_opens_yaml_editor(cx: &mut TestAppContext) {
    let (_tmp, handle, app_state, _main_view) = open_test_window(cx, true).await;

    let first_pid = cx
        .update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(cx.theme().is_dark());

            // Theme switch propagates to GPUI Kit Theme immediately
            app_state.update(cx, |s, cx| s.set_theme("light", cx));
            window.render_frame(cx);
            assert!(!cx.theme().is_dark());

            app_state.update(cx, |s, cx| s.set_theme("dark", cx));
            window.render_frame(cx);
            assert!(cx.theme().is_dark());

            // Navigate to Profiles and click Edit on the active profile
            let first_pid = app_state.read(cx).profiles.active_id().to_string();
            assert!(!first_pid.is_empty());
            window.click("nav-profiles", cx);
            let edit_btn_id =
                gpui_kit::SharedString::from(format!("profile-edit-yaml-{first_pid}"));
            window.click(edit_btn_id, cx);
            first_pid
        })
        .unwrap();
    let _ = first_pid;

    // Effect queue flushed after the click turn -> ConfigEditorView mounts
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("cfg-ed-save").visible());
        assert_eq!(window.find("cfg-ed-save").disabled(), Some(true));
        window.click("cfg-ed-back", cx);
    })
    .unwrap();

    // Effect queue flushed after back button -> returns to Profiles, then open ScriptEditorView
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("nav-profiles").visible());

        let first_sid = app_state
            .read(cx)
            .scripts
            .sorted_scripts()
            .first()
            .expect("demo script")
            .id
            .clone();
        window.click("nav-scripts", cx);
        let script_edit_btn = gpui_kit::SharedString::from(format!("script-edit-{first_sid}"));
        window.click(script_edit_btn, cx);
    })
    .unwrap();

    // Effect queue flushed -> ScriptEditorView mounts and closes cleanly
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("scr-ed-save").visible());
        assert_eq!(window.find("scr-ed-save").disabled(), Some(true));
        window.click("scr-ed-back", cx);
    })
    .unwrap();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("nav-scripts").visible());
    })
    .unwrap();
}
