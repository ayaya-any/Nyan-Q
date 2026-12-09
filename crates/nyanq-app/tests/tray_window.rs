#![cfg(windows)]

use anyhow::{Context as _, Result, ensure};
use gpui_kit::component::TitleBar;
use gpui_kit::{AnyWindowHandle, AppContext as _, AsyncApp, Entity, WindowOptions};
use nyanq_app::assets::NyanAssets;
use nyanq_app::init_nyanq;
use nyanq_app::shell::{MainWindow, NavPage};
use nyanq_app::single_instance::SingleInstanceGuard;
use nyanq_app::state::AppState;
use nyanq_core::paths::AppPaths;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsIconic, IsWindowVisible, PostMessageW, WM_CLOSE,
};

#[test]
#[ignore = "requires an interactive Windows desktop and creates a temporary tray icon"]
fn close_hides_the_window_second_launch_restores_it_and_normal_close_quits() {
    let data_dir = tempfile::tempdir().expect("create isolated Nyan-Q data directory");
    AppPaths::set_data_dir_override(data_dir.path());
    let result = Rc::new(RefCell::new(None));
    let test_result = result.clone();

    gpui_kit::application()
        .with_assets(NyanAssets)
        .run(move |cx| {
            init_nyanq("dark", cx);
            let app = cx.new(|cx| {
                let mut state = AppState::new(false, true, cx);
                state.settings.close_to_tray = true;
                state.settings.auto_check_update = false;
                state
            });
            let guard = Arc::new(SingleInstanceGuard::acquire(0).expect("acquire isolated pipe"));
            let app_for_window = app.clone();
            let window = gpui_kit::open_window(
                WindowOptions {
                    focus: false,
                    ..TitleBar::window_options()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        MainWindow::new(
                            app_for_window,
                            NavPage::Dashboard,
                            true,
                            Some(guard),
                            window,
                            cx,
                        )
                    })
                },
            );

            cx.spawn(async move |cx| {
                let outcome = match window.await {
                    Ok((handle, _)) => check_close_and_reopen(handle, app, cx).await,
                    Err(error) => Err(error),
                };
                let quit_requested = outcome.is_ok();
                *test_result.borrow_mut() = Some(outcome);
                if quit_requested {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    *test_result.borrow_mut() = Some(Err(anyhow::anyhow!("normal close did not quit")));
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });

    AppPaths::clear_data_dir_override();
    result
        .borrow_mut()
        .take()
        .expect("tray check completed")
        .unwrap();
}

async fn check_close_and_reopen(
    handle: AnyWindowHandle,
    app: Entity<AppState>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let hwnd = handle
        .update(cx, |_, window, _| {
            match HasWindowHandle::window_handle(window) {
                Ok(handle) => match handle.as_raw() {
                    RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
                    _ => None,
                },
                Err(_) => None,
            }
        })?
        .context("main window has no HWND")?;

    ensure!(
        unsafe { IsWindowVisible(hwnd) } != 0,
        "main window did not open"
    );
    ensure!(
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0,
        "could not request close"
    );
    for _ in 0..25 {
        ensure!(
            unsafe { IsIconic(hwnd) } == 0,
            "close minimized the window instead of hiding it"
        );
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            break;
        }
        cx.background_executor()
            .timer(Duration::from_millis(80))
            .await;
    }
    ensure!(
        unsafe { IsWindowVisible(hwnd) } == 0,
        "close did not hide the window"
    );
    ensure!(
        !cx.update(|cx| app.read(cx).window_visible),
        "foreground polling was not paused"
    );

    ensure!(
        SingleInstanceGuard::acquire(0).is_none(),
        "window lost its single-instance guard"
    );
    for _ in 0..25 {
        if unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 } {
            ensure!(
                cx.update(|cx| app.read(cx).window_visible),
                "foreground polling did not resume"
            );
            app.update(cx, |state, _| state.settings.close_to_tray = false);
            ensure!(
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0,
                "could not request close with close-to-tray disabled"
            );
            return Ok(());
        }
        cx.background_executor()
            .timer(Duration::from_millis(80))
            .await;
    }
    anyhow::bail!("the existing window did not show after a second launch")
}
