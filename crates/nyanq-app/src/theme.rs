use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Window, px, rgb};
use nyanq_core::formatters::DelayTier;

/// Resolves `"dark"` / `"light"` / `"system"` into GPUI Kit's `ThemeMode`.
pub fn resolve_theme_mode(mode: &str) -> ThemeMode {
    match mode.trim().to_ascii_lowercase().as_str() {
        "light" => ThemeMode::Light,
        "system" => {
            if detect_system_prefers_light() {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
        _ => ThemeMode::Dark,
    }
}

/// Applies Nyan-Q's refined Dark/Light semantic theme through `Theme::change` + `Theme::update`
/// so colors, gradient tokens, and Base scrollbars/handles remain fully synchronized.
pub fn apply_app_theme(mode_str: &str, window: Option<&mut Window>, cx: &mut App) {
    let mode = resolve_theme_mode(mode_str);
    Theme::change(mode, window, cx);

    Theme::update(cx, |theme| {
        theme.font_family = "Microsoft YaHei UI".into();
        theme.mono_font_family = "Cascadia Mono".into();
        theme.font_size = px(14.0);
        theme.mono_font_size = px(13.0);
        theme.radius = px(8.0);
        theme.radius_lg = px(14.0);

        match mode {
            ThemeMode::Dark => {
                // Cohesive dark desktop palette aligned with Nyan-Q visual identity
                theme.colors.background = rgb(0x1E1E1E).into();
                theme.colors.sidebar = rgb(0x18181A).into();
                theme.colors.sidebar_border = rgb(0x2E2E32).into();
                theme.colors.sidebar_accent = rgb(0x173B5C).into();
                theme.colors.sidebar_accent_foreground = rgb(0xD8EAFF).into();
                theme.colors.sidebar_foreground = rgb(0xE8E8EC).into();
                theme.colors.title_bar = rgb(0x18181A).into();
                theme.colors.title_bar_border = rgb(0x2E2E32).into();
                theme.colors.group_box = rgb(0x252527).into();
                theme.colors.group_box_foreground = rgb(0xF1F1F1).into();
                theme.colors.popover = rgb(0x28282B).into();
                theme.colors.popover_foreground = rgb(0xF1F1F1).into();
                theme.colors.foreground = rgb(0xF1F1F1).into();
                theme.colors.muted = rgb(0x2D2D30).into();
                theme.colors.muted_foreground = rgb(0xA6A6AE).into();
                theme.colors.border = rgb(0x38383D).into();
                theme.colors.input = rgb(0x424248).into();
                theme.colors.primary = rgb(0x5CA8FF).into();
                theme.colors.primary_hover = rgb(0x70B4FF).into();
                theme.colors.primary_active = rgb(0x4796F0).into();
                theme.colors.primary_foreground = rgb(0x061E36).into();
                theme.colors.secondary = rgb(0x2B2F36).into();
                theme.colors.secondary_hover = rgb(0x343942).into();
                theme.colors.secondary_active = rgb(0x242830).into();
                theme.colors.secondary_foreground = rgb(0xE4ECF5).into();
                theme.colors.accent = rgb(0x2E3440).into();
                theme.colors.accent_foreground = rgb(0xF1F1F1).into();
                theme.colors.info = rgb(0x5CA8FF).into();
                theme.colors.info_foreground = rgb(0x061E36).into();
                theme.colors.success = rgb(0x6CCB9A).into();
                theme.colors.success_foreground = rgb(0x082817).into();
                theme.colors.warning = rgb(0xE8C06A).into();
                theme.colors.warning_foreground = rgb(0x2B1F04).into();
                theme.colors.danger = rgb(0xF1707A).into();
                theme.colors.danger_foreground = rgb(0x3B0007).into();
                theme.colors.chart_1 = rgb(0x5CA8FF).into(); // Download
                theme.colors.chart_2 = rgb(0xE8B36A).into(); // Upload
                theme.colors.progress_bar = rgb(0x5CA8FF).into();
                theme.colors.ring = rgb(0x5CA8FF).into();
            }
            ThemeMode::Light => {
                // Cohesive light desktop palette aligned with Nyan-Q light theme
                theme.colors.background = rgb(0xF5F2FA).into();
                theme.colors.sidebar = rgb(0xFFFFFF).into();
                theme.colors.sidebar_border = rgb(0xDFD8EB).into();
                theme.colors.sidebar_accent = rgb(0xE9DDFF).into();
                theme.colors.sidebar_accent_foreground = rgb(0x260A61).into();
                theme.colors.sidebar_foreground = rgb(0x1D1A23).into();
                theme.colors.title_bar = rgb(0xFFFFFF).into();
                theme.colors.title_bar_border = rgb(0xDFD8EB).into();
                theme.colors.group_box = rgb(0xFFFFFF).into();
                theme.colors.group_box_foreground = rgb(0x1D1A23).into();
                theme.colors.popover = rgb(0xFFFFFF).into();
                theme.colors.popover_foreground = rgb(0x1D1A23).into();
                theme.colors.foreground = rgb(0x1D1A23).into();
                theme.colors.muted = rgb(0xECE6F6).into();
                theme.colors.muted_foreground = rgb(0x625A71).into();
                theme.colors.border = rgb(0xD8D0E4).into();
                theme.colors.input = rgb(0xC9BFE0).into();
                theme.colors.primary = rgb(0x6B4CC8).into();
                theme.colors.primary_hover = rgb(0x5C3DB8).into();
                theme.colors.primary_active = rgb(0x4E32A4).into();
                theme.colors.primary_foreground = rgb(0xFFFFFF).into();
                theme.colors.secondary = rgb(0xEDE7F6).into();
                theme.colors.secondary_hover = rgb(0xE2D9F1).into();
                theme.colors.secondary_active = rgb(0xD6C9EB).into();
                theme.colors.secondary_foreground = rgb(0x1D1A23).into();
                theme.colors.accent = rgb(0xEAE2F7).into();
                theme.colors.accent_foreground = rgb(0x1D1A23).into();
                theme.colors.info = rgb(0x2E6F8F).into();
                theme.colors.info_foreground = rgb(0xFFFFFF).into();
                theme.colors.success = rgb(0x167B49).into();
                theme.colors.success_foreground = rgb(0xFFFFFF).into();
                theme.colors.warning = rgb(0x9A6A08).into();
                theme.colors.warning_foreground = rgb(0xFFFFFF).into();
                theme.colors.danger = rgb(0xBA1A1A).into();
                theme.colors.danger_foreground = rgb(0xFFFFFF).into();
                theme.colors.chart_1 = rgb(0x3D6FC0).into(); // Download
                theme.colors.chart_2 = rgb(0xC07A1F).into(); // Upload
                theme.colors.progress_bar = rgb(0x6B4CC8).into();
                theme.colors.ring = rgb(0x6B4CC8).into();
            }
        }
    });
}

/// Maps latency tier strictly onto semantic theme colors (no raw hex in feature views).
pub fn delay_semantic_color(tier: DelayTier, theme: &Theme) -> Hsla {
    match tier {
        DelayTier::Untested => theme.muted_foreground,
        DelayTier::Timeout => theme.danger,
        DelayTier::Fast => theme.success,
        DelayTier::Medium => theme.warning,
        DelayTier::Slow => theme.danger,
    }
}

#[cfg(windows)]
fn detect_system_prefers_light() -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, REG_DWORD, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW,
    };

    let subkey: Vec<u16> = OsStr::new(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
    )
    .encode_wide()
    .chain(Some(0))
    .collect();
    let name: Vec<u16> = OsStr::new("AppsUseLightTheme")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if rc != 0 {
        return false;
    }
    let mut ty = 0u32;
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            (&mut val as *mut u32).cast(),
            &mut size,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    rc == 0 && ty == REG_DWORD && val != 0
}

#[cfg(not(windows))]
fn detect_system_prefers_light() -> bool {
    false
}
