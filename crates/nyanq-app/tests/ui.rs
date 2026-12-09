use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, px, size,
};
use nyanq_app::init_nyanq;
use nyanq_app::shell::{MainWindow, NavPage};
use nyanq_app::state::AppState;
use nyanq_core::paths::AppPaths;

async fn open_demo_window(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    gpui_kit::AnyWindowHandle,
    Entity<AppState>,
    Entity<MainWindow>,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    AppPaths::set_data_dir_override(tmp.path().to_path_buf());
    AppPaths::ensure_directories().expect("ensure dirs");

    cx.update(|cx| init_nyanq("dark", cx));
    let app_state = cx.new(|cx| AppState::new(true, false, cx));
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
        .expect("open demo window");

    (tmp, handle, app_state, main_view)
}

#[gpui_kit::test]
async fn navigates_all_eight_pages_and_toggles_dashboard_switches(cx: &mut TestAppContext) {
    let (_tmp, handle, app_state, main_view) = open_demo_window(cx).await;

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(main_view.read(cx).active_page(), NavPage::Dashboard);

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
    let (_tmp, handle, app_state, _main_view) = open_demo_window(cx).await;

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
    let (_tmp, handle, app_state, _main_view) = open_demo_window(cx).await;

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
            let edit_btn_id = gpui_kit::SharedString::from(format!("profile-edit-yaml-{first_pid}"));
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
