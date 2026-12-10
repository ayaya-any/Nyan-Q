use super::TrayAction;
use super::overflow::{Overflow, prevent_activation};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, DismissEvent, DisplayId, Edges, Entity,
    Focusable as _, IntoElement, ParentElement as _, Pixels, Render, Size, Styled as _,
    Subscription, Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, div, point, px, size,
};
use nyanq_core::types::AppSettings;
use raw_window_handle::RawWindowHandle;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use tray_icon::TrayIcon;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Dwm::{
    DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CalculatePopupWindowPosition, GetSystemMetrics, GetWindowRect, SM_MENUDROPALIGNMENT,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTALIGN, TPM_WORKAREA,
};

const MENU_WIDTH: f32 = 192.;
const MENU_HEIGHT: f32 = 228.;
const SHADOW_PADDING: f32 = 12.;

struct PopupPlacement {
    window_bounds: Bounds<Pixels>,
    client_origin: POINT,
    display_id: DisplayId,
    menu_size: Size<Pixels>,
    shadow_insets: Edges<Pixels>,
    align_bottom: bool,
}

#[derive(Clone, Copy, Default)]
enum MenuWindow {
    #[default]
    Closed,
    Opening,
    Cancelling,
    Open(AnyWindowHandle),
}

#[derive(Default)]
pub(super) struct TrayMenu {
    window: Rc<Cell<MenuWindow>>,
}

impl TrayMenu {
    pub(super) fn show(
        &self,
        position: (i32, i32),
        settings: &AppSettings,
        tray: &TrayIcon,
        overflow: Option<Overflow>,
        cx: &mut App,
        dispatch: impl Fn(TrayAction, &mut App) + 'static,
    ) {
        if !matches!(self.window.get(), MenuWindow::Closed) {
            return;
        }
        let Some(placement) = popup_position(position) else {
            let tray = tray.clone();
            cx.foreground_executor()
                .spawn(async move { tray.show_menu() })
                .detach();
            return;
        };

        self.window.set(MenuWindow::Opening);
        let state = self.window.clone();
        let mode = settings.mode.clone();
        let system_proxy = settings.system_proxy_enabled;
        let tun = settings.tun_enabled;
        let menu_size = placement.menu_size;
        let fallback_on_activation_error = tray.clone();
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(placement.window_bounds)),
                display_id: Some(placement.display_id),
                kind: WindowKind::PopUp,
                titlebar: Some(TitlebarOptions {
                    title: Some("Nyan-Q 托盘菜单".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_background: WindowBackgroundAppearance::Transparent,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                show: overflow.is_some(),
                focus: overflow.is_none(),
                ..Default::default()
            },
            move |window, cx| {
                let cancelling = matches!(state.get(), MenuWindow::Cancelling);
                state.set(MenuWindow::Open(window.window_handle()));
                disable_native_frame(window);
                let activation_failed =
                    overflow.is_some() && !window_hwnd(window).is_some_and(prevent_activation);
                let dispatch = Rc::new(dispatch);
                let menu = PopupMenu::build(window, cx, |menu, _, _| {
                    let item = |label: &'static str, action: TrayAction| {
                        let dispatch = dispatch.clone();
                        PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let dispatch = dispatch.clone();
                            let action = action.clone();
                            cx.defer(move |cx| dispatch(action, cx));
                        })
                    };
                    menu.accessibility_label("Nyan-Q 托盘菜单")
                        .min_w(menu_size.width)
                        .max_w(menu_size.width)
                        .max_h(menu_size.height)
                        .scrollable(menu_size.height < px(MENU_HEIGHT))
                        .item(item("打开 Nyan-Q", TrayAction::ShowWindow))
                        .separator()
                        .item(
                            item("规则模式", TrayAction::SetMode("rule".into()))
                                .checked(mode == "rule"),
                        )
                        .item(
                            item("全局模式", TrayAction::SetMode("global".into()))
                                .checked(mode == "global"),
                        )
                        .item(
                            item("直连模式", TrayAction::SetMode("direct".into()))
                                .checked(mode == "direct"),
                        )
                        .separator()
                        .item(
                            item("系统代理", TrayAction::ToggleSystemProxy(!system_proxy))
                                .checked(system_proxy),
                        )
                        .item(item("TUN 模式", TrayAction::ToggleTun(!tun)).checked(tun))
                        .separator()
                        .item(item("退出 Nyan-Q", TrayAction::Quit).danger())
                });
                if cancelling || activation_failed {
                    window.remove_window();
                    if !cancelling {
                        tracing::warn!("could not make the tray overflow menu non-activating");
                        cx.foreground_executor()
                            .spawn(async move {
                                fallback_on_activation_error.show_menu();
                            })
                            .detach();
                    }
                } else if overflow.is_none() {
                    menu.focus_handle(cx).focus(window, cx);
                    window.activate_window();
                }
                let overflow = overflow.filter(|_| !cancelling && !activation_failed);
                let popup =
                    cx.new(|cx| MenuPopup::new(menu, state, placement, overflow, window, cx));
                cx.new(|cx| {
                    gpui_kit::base::Root::new(popup, window, cx).bg(gpui_kit::transparent_black())
                })
            },
        );
        let state = self.window.clone();
        let native_fallback = tray.clone();
        cx.spawn(async move |_| {
            if let Err(error) = task.await {
                let previous = state.replace(MenuWindow::Closed);
                tracing::warn!(%error, "failed to open the tray menu window");
                if matches!(previous, MenuWindow::Opening) {
                    native_fallback.show_menu();
                }
            }
        })
        .detach();
    }

    pub(super) fn dismiss(&self, cx: &mut App) {
        match self.window.get() {
            MenuWindow::Opening => self.window.set(MenuWindow::Cancelling),
            MenuWindow::Open(handle) => {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            _ => {}
        }
    }
}

struct MenuPopup {
    menu: Entity<PopupMenu>,
    window: Rc<Cell<MenuWindow>>,
    placement: PopupPlacement,
    _subscriptions: [Subscription; 2],
    _overflow_monitor: Option<Task<()>>,
}

impl MenuPopup {
    fn new(
        menu: Entity<PopupMenu>,
        state: Rc<Cell<MenuWindow>>,
        placement: PopupPlacement,
        overflow: Option<Overflow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dismiss = cx.subscribe_in(&menu, window, |_, _, _: &DismissEvent, window, _| {
            window.remove_window();
        });
        let activation = cx.observe_window_activation(window, move |this, window, cx| {
            if overflow.is_some() {
                return;
            }
            if !window.is_window_active() {
                window.remove_window();
                return;
            }
            let origin = this.placement.client_origin;
            // Moving the native window sends WM_MOVE back into GPUI. Run after this update.
            cx.spawn_in(window, async move |_, cx| {
                if let Ok(Some(hwnd)) = cx.update(|window, _| window_hwnd(window)) {
                    align_client_origin(hwnd, origin);
                }
            })
            .detach();
        });
        let overflow_monitor = overflow.map(|overflow| {
            let origin = placement.client_origin;
            cx.spawn_in(window, async move |_, cx| {
                if let Ok(Some(hwnd)) = cx.update(|window, _| window_hwnd(window)) {
                    align_client_origin(hwnd, origin);
                }
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let still_open = cx
                        .update(|window, _| {
                            if window_hwnd(window)
                                .is_some_and(|hwnd| !overflow.should_dismiss(hwnd))
                            {
                                return true;
                            }
                            window.remove_window();
                            false
                        })
                        .unwrap_or(false);
                    if !still_open {
                        break;
                    }
                }
            })
        });
        Self {
            menu,
            window: state,
            placement,
            _subscriptions: [dismiss, activation],
            _overflow_monitor: overflow_monitor,
        }
    }
}

impl Drop for MenuPopup {
    fn drop(&mut self) {
        self.window.set(MenuWindow::Closed);
    }
}

impl Render for MenuPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let insets = &self.placement.shadow_insets;
        let popup = div()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .pt(insets.top)
            .pr(insets.right)
            .pb(insets.bottom)
            .pl(insets.left)
            .child(self.menu.clone());
        if self.placement.align_bottom {
            popup.justify_end()
        } else {
            popup
        }
    }
}

fn window_hwnd(window: &Window) -> Option<HWND> {
    let handle = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

fn disable_native_frame(window: &Window) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    // The menu paints its own rounded surface and shadow inside the window.
    for (attribute, value) in [
        (DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED),
        (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND),
    ] {
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute as u32,
                (&value as *const i32).cast(),
                std::mem::size_of_val(&value) as u32,
            );
        }
    }
}

fn align_client_origin(hwnd: HWND, target: POINT) {
    // GPUI centers the frame insets when positioning the window, but Windows can
    // use an asymmetric frame around its client area.
    let mut client = POINT::default();
    let mut window = RECT::default();
    unsafe {
        if ClientToScreen(hwnd, &mut client) == 0 || GetWindowRect(hwnd, &mut window) == 0 {
            return;
        }
        if client.x != target.x || client.y != target.y {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                window.left + target.x - client.x,
                window.top + target.y - client.y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
    }
}

fn popup_position((x, y): (i32, i32)) -> Option<PopupPlacement> {
    let cursor = POINT { x, y };
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (96, 96);
    let dpi_result =
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    let scale = if dpi_result >= 0 && dpi_x > 0 {
        dpi_x as f32 / 96.
    } else {
        1.
    };
    let work = info.rcWork;
    let menu_size = SIZE {
        cx: ((MENU_WIDTH * scale).round() as i32).min(work.right - work.left),
        cy: ((MENU_HEIGHT * scale).round() as i32).min(work.bottom - work.top),
    };
    if menu_size.cx <= 0 || menu_size.cy <= 0 {
        return None;
    }
    let alignment = if unsafe { GetSystemMetrics(SM_MENUDROPALIGNMENT) } == 0 {
        TPM_LEFTALIGN
    } else {
        TPM_RIGHTALIGN
    };
    let mut menu = RECT::default();
    if unsafe {
        CalculatePopupWindowPosition(
            &cursor,
            &menu_size,
            alignment | TPM_BOTTOMALIGN | TPM_WORKAREA,
            std::ptr::null(),
            &mut menu,
        )
    } == 0
    {
        return None;
    }

    // Place the visible menu like a native popup. Its shadow may only use the
    // remaining space inside the work area, so it cannot cover the taskbar.
    let padding = (SHADOW_PADDING * scale).round() as i32;
    let window = RECT {
        left: (menu.left - padding).max(work.left),
        top: (menu.top - padding).max(work.top),
        right: (menu.right + padding).min(work.right),
        bottom: (menu.bottom + padding).min(work.bottom),
    };
    let logical = |device_px| px(device_px as f32 / scale);
    Some(PopupPlacement {
        window_bounds: Bounds::new(
            point(logical(window.left), logical(window.top)),
            size(
                logical(window.right - window.left),
                logical(window.bottom - window.top),
            ),
        ),
        client_origin: POINT {
            x: window.left,
            y: window.top,
        },
        display_id: DisplayId::from(monitor as usize as u64),
        menu_size: size(logical(menu_size.cx), logical(menu_size.cy)),
        shadow_insets: Edges {
            top: logical(menu.top - window.top),
            right: logical(window.right - menu.right),
            bottom: logical(window.bottom - menu.bottom),
            left: logical(menu.left - window.left),
        },
        align_bottom: menu.bottom <= cursor.y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::NyanAssets;
    use crate::tray::TrayController;
    use anyhow::{Context as _, Result, ensure};
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::{AsyncApp, Background};
    use nyanq_core::types::TrayStatus;
    use std::cell::RefCell;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::HINSTANCE;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GWLP_HINSTANCE, GetAncestor,
        GetForegroundWindow, GetWindowLongPtrW, HWND_TOPMOST, IsWindow, IsWindowVisible,
        MA_NOACTIVATE, PostMessageW, RegisterClassW, SW_HIDE, SWP_NOMOVE, SWP_SHOWWINDOW,
        SendMessageW, ShowWindowAsync, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEACTIVATE, WM_MOUSEMOVE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE, WindowFromPoint,
    };

    struct MainWindow;

    impl Render for MainWindow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct TestPanel(HWND);

    impl TestPanel {
        fn new(main: HWND, (x, y): (i32, i32), class: &str) -> Result<Self> {
            let class: Vec<u16> = class.encode_utf16().chain([0]).collect();
            let instance = unsafe { GetWindowLongPtrW(main, GWLP_HINSTANCE) } as HINSTANCE;
            let window_class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            ensure!(unsafe { RegisterClassW(&window_class) } != 0);
            let window = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP | WS_VISIBLE,
                    x - 12,
                    y - 12,
                    96,
                    96,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null(),
                )
            };
            ensure!(
                !window.is_null(),
                "could not open a simulated tray test panel"
            );
            Ok(Self(window))
        }

        fn prepare_click(&self, (x, y): (i32, i32)) -> Result<()> {
            ensure!(
                unsafe {
                    SetWindowPos(
                        self.0,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    )
                } != 0,
                "could not raise the simulated tray test panel"
            );
            ensure!(
                unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) } == self.0,
                "the simulated tray test panel did not receive the hit at ({x}, {y})"
            );
            Ok(())
        }
    }

    impl Drop for TestPanel {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop and creates a temporary tray icon"]
    fn tray_popup_supports_keyboard_actions_and_dismissal() {
        let result = Rc::new(RefCell::new(None));
        let outcome = result.clone();
        gpui_kit::application()
            .with_assets(NyanAssets)
            .run(move |cx| {
                crate::init_nyanq("dark", cx);
                let main = gpui_kit::open_window(
                    WindowOptions {
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| cx.new(|_| MainWindow),
                );
                cx.spawn(async move |cx| {
                    let checked = async {
                        let (main, _) = main.await?;
                        check_popup(main, cx).await
                    }
                    .await;
                    *outcome.borrow_mut() = Some(checked);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        result
            .borrow_mut()
            .take()
            .expect("tray popup check completed")
            .unwrap();
    }

    async fn check_popup(main: AnyWindowHandle, cx: &mut AsyncApp) -> Result<()> {
        const VK_ESCAPE: usize = 0x1b;
        const VK_DOWN: usize = 0x28;
        const VK_RETURN: usize = 0x0d;

        let tray = TrayController::create(TrayStatus::Default, "rule", false, false)
            .map_err(anyhow::Error::msg)?;
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let primary = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST) };
        ensure!(unsafe { GetMonitorInfoW(primary, &mut monitor) } != 0);
        let work = monitor.rcWork;
        let anchor = ((work.left + work.right) / 2, work.bottom - 24);
        let action = Rc::new(RefCell::new(None));
        let open = |position, cx: &mut App| {
            let action = action.clone();
            tray.show_menu(position, &AppSettings::default(), cx, move |chosen, _| {
                *action.borrow_mut() = Some(chosen);
            });
        };

        cx.update(|cx| {
            open(anchor, cx);
            open(anchor, cx);
        });
        let hwnd = wait_for_popup(&tray, true, cx).await?;
        check_position(&tray, hwnd, anchor, cx)?;
        check_hover(&tray, hwnd, cx).await?;
        send_key(hwnd, VK_ESCAPE)?;
        wait_for_close(hwnd, cx)
            .await
            .context("dismissing with Escape")?;
        ensure!(action.borrow().is_none(), "Escape triggered a command");

        let anchor = (work.right - 6, monitor.rcMonitor.bottom - 2);
        cx.update(|cx| open(anchor, cx));
        let hwnd = wait_for_popup(&tray, true, cx).await?;
        check_position(&tray, hwnd, anchor, cx)?;
        send_key(hwnd, VK_DOWN)?;
        send_key(hwnd, VK_DOWN)?;
        send_key(hwnd, VK_RETURN)?;
        wait_for_close(hwnd, cx)
            .await
            .context("choosing the keyboard selection")?;
        ensure!(
            action.borrow().as_ref() == Some(&TrayAction::SetMode("rule".to_string())),
            "keyboard selection did not invoke the rule mode command"
        );

        let anchor = (work.left + 6, work.top + 6);
        cx.update(|cx| open(anchor, cx));
        let hwnd = wait_for_popup(&tray, true, cx).await?;
        check_position(&tray, hwnd, anchor, cx)?;
        main.update(cx, |_, window, _| window.activate_window())?;
        wait_for_close(hwnd, cx)
            .await
            .context("dismissing on focus loss")?;

        let owner = main
            .update(cx, |_, window, _| window_hwnd(window))?
            .context("overflow test window has no native handle")?;
        let anchor = (work.left + 40, work.top + 80);
        let source = TestPanel::new(owner, anchor, "TopLevelWindowForOverflowXamlIsland")?;
        // A visible overflow panel can still be covered by another topmost window.
        let cover = TestPanel::new(owner, anchor, "NyanQTrayTestCover")?;
        cover.prepare_click(anchor)?;
        ensure!(
            Overflow::at(anchor).is_none(),
            "covered overflow was detected at the click position"
        );

        let foreground = unsafe { GetForegroundWindow() };
        cx.update(|cx| {
            source.prepare_click(anchor)?;
            open(anchor, cx);
            Ok::<_, anyhow::Error>(())
        })?;
        let hwnd = wait_for_popup(&tray, false, cx).await?;
        let activation = unsafe { SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0) };
        ensure!(
            activation == MA_NOACTIVATE as isize,
            "WM_MOUSEACTIVATE returned {activation} for the overflow menu"
        );
        check_position(&tray, hwnd, anchor, cx)?;
        check_hover(&tray, hwnd, cx).await?;
        ensure!(
            unsafe { GetForegroundWindow() } == foreground,
            "opening the menu took focus from the previous window"
        );
        ensure!(
            unsafe { IsWindowVisible(source.0) } != 0,
            "moving into the menu hid the overflow source"
        );

        let first_row = first_row_position(&tray, cx)?;
        ensure!(unsafe { PostMessageW(hwnd, WM_LBUTTONDOWN, 1, first_row) } != 0);
        ensure!(unsafe { PostMessageW(hwnd, WM_LBUTTONUP, 0, first_row) } != 0);
        wait_for_close(hwnd, cx)
            .await
            .context("choosing an item in the passive popup")?;
        ensure!(
            *action.borrow() == Some(TrayAction::ShowWindow),
            "the passive popup did not dispatch its command"
        );

        cx.update(|cx| {
            source.prepare_click(anchor)?;
            open(anchor, cx);
            Ok::<_, anyhow::Error>(())
        })?;
        let hwnd = wait_for_popup(&tray, false, cx).await?;
        ensure!(unsafe { ShowWindowAsync(source.0, SW_HIDE) } != 0);
        wait_for_close(hwnd, cx)
            .await
            .context("dismissing after the overflow source closes")
    }

    fn check_position(
        tray: &TrayController,
        hwnd: HWND,
        (x, y): (i32, i32),
        cx: &mut AsyncApp,
    ) -> Result<()> {
        let MenuWindow::Open(handle) = tray.popup.window.get() else {
            anyhow::bail!("tray menu was closed before the placement check");
        };
        let (scale, body) = handle.update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            let popover: Background = cx.theme().popover.into();
            let body = window
                .painted_quads()
                .into_iter()
                .find(|quad| quad.background == popover)
                .map(|quad| quad.bounds);
            (window.scale_factor(), body)
        })?;
        let body = body.context("the menu surface did not paint")?;
        let mut origin = POINT::default();
        ensure!(unsafe { ClientToScreen(hwnd, &mut origin) } != 0);
        let width = (MENU_WIDTH * scale).round() as i32;
        let height = (MENU_HEIGHT * scale).round() as i32;
        let anchor = POINT { x, y };
        let mut expected = RECT::default();
        let alignment = if unsafe { GetSystemMetrics(SM_MENUDROPALIGNMENT) } == 0 {
            TPM_LEFTALIGN
        } else {
            TPM_RIGHTALIGN
        };
        ensure!(
            unsafe {
                CalculatePopupWindowPosition(
                    &anchor,
                    &SIZE {
                        cx: width,
                        cy: height,
                    },
                    alignment | TPM_BOTTOMALIGN | TPM_WORKAREA,
                    std::ptr::null(),
                    &mut expected,
                )
            } != 0
        );

        let left = origin.x as f32 + body.origin.x.as_f32();
        ensure!(
            (left - expected.left as f32).abs() <= 2.,
            "menu starts at {left}, native menu placement starts at {}",
            expected.left
        );
        let right = origin.x as f32 + body.right().as_f32();
        ensure!(
            (right - expected.right as f32).abs() <= 2.,
            "menu ends at {right}, native menu placement ends at {}",
            expected.right
        );
        let (edge, expected_edge) = if expected.bottom <= y {
            (body.bottom(), expected.bottom)
        } else {
            (body.origin.y, expected.top)
        };
        let edge = origin.y as f32 + edge.as_f32();
        ensure!(
            (edge - expected_edge as f32).abs() <= 2.,
            "menu's vertical anchor is at {edge}, native menu placement uses {expected_edge}"
        );
        Ok(())
    }

    async fn wait_for_popup(
        tray: &TrayController,
        active: bool,
        cx: &mut AsyncApp,
    ) -> Result<HWND> {
        for _ in 0..40 {
            if let MenuWindow::Open(handle) = tray.popup.window.get() {
                let hwnd = handle.update(cx, |_, window, _| {
                    (!active || window.is_window_active())
                        .then(|| window_hwnd(window))
                        .flatten()
                })?;
                if let Some(hwnd) = hwnd
                    && unsafe { IsWindowVisible(hwnd) } != 0
                {
                    return Ok(hwnd);
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        None.context("tray menu window did not become visible in the expected activation state")
    }

    fn send_key(window: HWND, key: usize) -> Result<()> {
        ensure!(unsafe { PostMessageW(window, WM_KEYDOWN, key, 1) } != 0);
        ensure!(unsafe { PostMessageW(window, WM_KEYUP, key, 1) } != 0);
        Ok(())
    }

    async fn check_hover(tray: &TrayController, hwnd: HWND, cx: &mut AsyncApp) -> Result<()> {
        let lparam = first_row_position(tray, cx)?;
        ensure!(unsafe { PostMessageW(hwnd, WM_MOUSEMOVE, 0, lparam) } != 0);
        let MenuWindow::Open(handle) = tray.popup.window.get() else {
            anyhow::bail!("tray menu was closed before the hover check");
        };
        for _ in 0..40 {
            let highlighted = handle.update(cx, |_, window, cx| {
                let accent: Background = cx.theme().tokens.accent.into();
                accent != cx.theme().popover.into()
                    && window
                        .painted_quads()
                        .iter()
                        .any(|quad| quad.background == accent)
            })?;
            if highlighted {
                return Ok(());
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        anyhow::bail!("the hovered menu item did not paint a visible highlight")
    }

    fn first_row_position(tray: &TrayController, cx: &mut AsyncApp) -> Result<isize> {
        let MenuWindow::Open(handle) = tray.popup.window.get() else {
            anyhow::bail!("tray menu was closed before the pointer check");
        };
        handle.update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            let x = (window.viewport_size().width.as_f32() * scale / 2.) as isize;
            let y = ((SHADOW_PADDING + 12.) * scale) as isize;
            (y << 16) | x
        })
    }

    async fn wait_for_close(hwnd: HWND, cx: &mut AsyncApp) -> Result<()> {
        for _ in 0..40 {
            if unsafe { IsWindow(hwnd) } == 0 {
                return Ok(());
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        anyhow::bail!("tray menu window did not close")
    }
}
