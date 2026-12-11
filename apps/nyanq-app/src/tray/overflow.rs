use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetCursorPos, GetWindowLongPtrW,
    IsWindowVisible, MA_NOACTIVATE, SetWindowLongPtrW, WM_MOUSEACTIVATE, WM_NCDESTROY,
    WS_EX_NOACTIVATE, WindowFromPoint,
};

#[derive(Clone, Copy)]
pub(super) struct Overflow(HWND);

impl Overflow {
    pub(super) fn at((x, y): (i32, i32)) -> Option<Self> {
        let window = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
        let mut class = [0; 64];
        let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        // Explorer uses different overflow hosts on Windows 10 and Windows 11.
        matches!(
            class.as_str(),
            "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland"
        )
        .then_some(Self(window))
    }

    pub(super) fn should_dismiss(self, menu: HWND) -> bool {
        if unsafe { IsWindowVisible(self.0) } == 0 {
            #[cfg(test)]
            eprintln!("overflow source is no longer visible");
            return true;
        }

        // A passive popup never has capture. Only check mouse buttons while it is open.
        let mouse_down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .into_iter()
            .any(|button| unsafe { GetAsyncKeyState(i32::from(button)) } < 0);
        let mut cursor = POINT::default();
        let dismiss = mouse_down
            && unsafe { GetCursorPos(&mut cursor) } != 0
            && unsafe { WindowFromPoint(cursor) } != menu;
        #[cfg(test)]
        if dismiss {
            eprintln!("desktop mouse is pressed outside the passive popup");
        }
        dismiss
    }
}

pub(super) fn prevent_activation(window: HWND) -> bool {
    unsafe {
        if SetWindowSubclass(window, Some(passive_menu_proc), 0, 0) == 0 {
            return false;
        }
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as isize);
    }
    true
}

unsafe extern "system" fn passive_menu_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    _: usize,
) -> LRESULT {
    // GPUI's default WM_MOUSEACTIVATE result also activates on mouse-follow-focus systems.
    if message == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    if message == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(window, Some(passive_menu_proc), subclass) };
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}
