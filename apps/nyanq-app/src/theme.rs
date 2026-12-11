use gpui_kit::component::highlighter::{HighlightTheme, ThemeStyle};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, ThemeToken};
use gpui_kit::{Anchor, App, Hsla, Window, linear_color_stop, linear_gradient, px, rgb, rgba};
use nyanq_core::formatters::DelayTier;
use std::sync::Arc;

/// Complete Material 3 semantic palette mirroring the original Qt Nyan-Q theme.
/// All raw color definitions live strictly inside `theme.rs`; feature views read
/// colors exclusively through `cx.theme()` and `nyan_palette(cx)`.
#[derive(Debug, Clone, Copy)]
pub struct NyanPalette {
    pub dark: bool,
    pub background: Hsla,
    pub surface: Hsla,
    pub surface_container: Hsla,
    pub surface_container_high: Hsla,
    pub surface_container_highest: Hsla,
    pub on_surface: Hsla,
    pub on_surface_variant: Hsla,
    pub outline: Hsla,
    pub outline_variant: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_container: Hsla,
    pub on_primary_container: Hsla,
    pub secondary: Hsla,
    pub on_secondary: Hsla,
    pub secondary_container: Hsla,
    pub on_secondary_container: Hsla,
    pub tertiary: Hsla,
    pub error: Hsla,
    pub on_error: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub chart_download: Hsla,
    pub chart_upload: Hsla,
    pub delay_fast: Hsla,
    pub delay_medium: Hsla,
    pub delay_slow: Hsla,
    pub hero_start: Hsla,
    pub hero_mid: Hsla,
    pub hero_end: Hsla,
    pub backdrop: Hsla,
}

impl NyanPalette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            background: rgb(0x1E1E1E).into(),
            surface: rgb(0x1C1C1C).into(),
            surface_container: rgb(0x252526).into(),
            surface_container_high: rgb(0x2D2D30).into(),
            surface_container_highest: rgb(0x333337).into(),
            on_surface: rgb(0xF1F1F1).into(),
            on_surface_variant: rgb(0xC8C8C8).into(),
            outline: rgb(0x5A5A5A).into(),
            outline_variant: rgb(0x3A3A3A).into(),
            primary: rgb(0x5CA8FF).into(),
            on_primary: rgb(0x061E36).into(),
            primary_container: rgb(0x173B5C).into(),
            on_primary_container: rgb(0xD8EAFF).into(),
            secondary: rgb(0x9EC5E2).into(),
            on_secondary: rgb(0x0B2A3A).into(),
            secondary_container: rgb(0x243A4A).into(),
            on_secondary_container: rgb(0xD6EBF8).into(),
            tertiary: rgb(0xE8B36A).into(),
            error: rgb(0xF1707A).into(),
            on_error: rgb(0x3B0007).into(),
            success: rgb(0x6CCB9A).into(),
            warning: rgb(0xE8C06A).into(),
            chart_download: rgb(0x5CA8FF).into(),
            chart_upload: rgb(0xE8B36A).into(),
            delay_fast: rgb(0x6FE0A6).into(),
            delay_medium: rgb(0xF7CA74).into(),
            delay_slow: rgb(0xFFB4A5).into(),
            hero_start: rgb(0x1B3A52).into(),
            hero_mid: rgb(0x245C7A).into(),
            hero_end: rgb(0x2E86A8).into(),
            backdrop: rgba(0x0000_00A0).into(),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            background: rgb(0xF5F2FA).into(),
            surface: rgb(0xFFFFFF).into(),
            surface_container: rgb(0xF0EBF7).into(),
            surface_container_high: rgb(0xE9E2F2).into(),
            surface_container_highest: rgb(0xDED5EB).into(),
            on_surface: rgb(0x1D1A23).into(),
            on_surface_variant: rgb(0x625A71).into(),
            outline: rgb(0x8B8199).into(),
            outline_variant: rgb(0xD8D0E4).into(),
            primary: rgb(0x6B4CC8).into(),
            on_primary: rgb(0xFFFFFF).into(),
            primary_container: rgb(0xE9DDFF).into(),
            on_primary_container: rgb(0x260A61).into(),
            secondary: rgb(0x2E6F8F).into(),
            on_secondary: rgb(0xFFFFFF).into(),
            secondary_container: rgb(0xD2ECF7).into(),
            on_secondary_container: rgb(0x082C3B).into(),
            tertiary: rgb(0x9A452C).into(),
            error: rgb(0xBA1A1A).into(),
            on_error: rgb(0xFFFFFF).into(),
            success: rgb(0x167B49).into(),
            warning: rgb(0x92600A).into(),
            chart_download: rgb(0x3D6FC0).into(),
            chart_upload: rgb(0xC07A1F).into(),
            delay_fast: rgb(0x1F8A55).into(),
            delay_medium: rgb(0x9A6A08).into(),
            delay_slow: rgb(0xB84A32).into(),
            hero_start: rgb(0x5A3EE0).into(),
            hero_mid: rgb(0x7B5AF5).into(),
            hero_end: rgb(0xA375FF).into(),
            backdrop: rgba(0x1712_2078).into(),
        }
    }

    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }
}

/// Returns the active Nyan-Q Material 3 semantic palette for the current theme.
pub fn nyan_palette(cx: &App) -> NyanPalette {
    nyan_palette_for_theme(cx.theme())
}

/// Returns the Nyan-Q palette corresponding to a `Theme` reference.
pub fn nyan_palette_for_theme(theme: &Theme) -> NyanPalette {
    if theme.is_dark() {
        NyanPalette::dark()
    } else {
        NyanPalette::light()
    }
}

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

/// Applies Nyan-Q's Dark/Light Material 3 theme through `Theme::change` + `Theme::update`,
/// keeping GPUI Component colors, gradient tokens, scrollbars, overlays, and code editor
/// syntax/gutter styling fully synchronized with the original Qt visual system.
pub fn apply_app_theme(mode_str: &str, window: Option<&mut Window>, cx: &mut App) {
    let mode = resolve_theme_mode(mode_str);
    Theme::change(mode, window, cx);
    let p = NyanPalette::for_mode(mode);

    Theme::update(cx, |theme| {
        theme.font_family = "Microsoft YaHei UI".into();
        theme.mono_font_family = "Cascadia Mono".into();
        // Keep GPUI Kit's standard 16px rem root so all built-in controls,
        // rem-based spacing, and typography match Qt's exact proportions.
        theme.font_size = px(16.0);
        theme.mono_font_size = px(12.5);
        theme.radius = px(12.0);
        theme.radius_lg = px(20.0);
        theme.notification.placement = Anchor::BottomCenter;
        theme.notification.margins.bottom = px(28.);

        let (
            primary_hover,
            primary_active,
            tonal_hover,
            tonal_active,
            danger_hover,
            danger_active,
            success_hover,
            success_active,
            warning_hover,
            warning_active,
            info_hover,
            info_active,
        ): (
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
            Hsla,
        ) = if p.dark {
            (
                rgb(0x70B4FF).into(),
                rgb(0x4796F0).into(),
                rgb(0x2D475A).into(),
                rgb(0x1E3140).into(),
                rgb(0xF5848D).into(),
                rgb(0xDC5C66).into(),
                rgb(0x7ED4A7).into(),
                rgb(0x58B685).into(),
                rgb(0xEFCC7F).into(),
                rgb(0xD4AC56).into(),
                rgb(0x70B4FF).into(),
                rgb(0x4796F0).into(),
            )
        } else {
            (
                rgb(0x5C3DB8).into(),
                rgb(0x4E32A4).into(),
                rgb(0xC2E4F4).into(),
                rgb(0xB3DCEF).into(),
                rgb(0xA41616).into(),
                rgb(0x8D1212).into(),
                rgb(0x126A3E).into(),
                rgb(0x0E5933).into(),
                rgb(0x7E5208).into(),
                rgb(0x6B4506).into(),
                rgb(0x265E7A).into(),
                rgb(0x1E4E66).into(),
            )
        };

        // Core surfaces (Qt: surface -> chrome, background -> content, surfaceContainer -> cards)
        theme.colors.background = p.background;
        theme.colors.foreground = p.on_surface;
        theme.colors.sidebar = p.surface;
        theme.colors.sidebar_border = p.outline_variant;
        theme.colors.sidebar_accent = p.primary_container;
        theme.colors.sidebar_accent_foreground = p.on_primary_container;
        theme.colors.sidebar_foreground = p.on_surface_variant;
        theme.colors.sidebar_primary = p.primary;
        theme.colors.sidebar_primary_foreground = p.on_primary;
        theme.colors.title_bar = p.surface;
        theme.colors.title_bar_border = p.outline_variant;
        theme.colors.status_bar = p.surface_container;
        theme.colors.status_bar_border = p.outline_variant;
        theme.colors.group_box = p.surface_container;
        theme.colors.group_box_foreground = p.on_surface;
        theme.colors.popover = p.surface_container_high;
        theme.colors.popover_foreground = p.on_surface;
        theme.colors.accordion = p.surface_container;

        // Neutral / muted / borders / inputs
        theme.colors.muted = p.surface_container_high;
        theme.colors.muted_foreground = p.on_surface_variant;
        // Menus paint this accent over the popover color for pointer and keyboard highlights.
        theme.colors.accent = p.surface_container_highest.blend(p.primary.opacity(0.10));
        theme.colors.accent_foreground = p.on_surface;
        theme.colors.border = p.outline_variant;
        theme.colors.input = p.outline;
        theme.colors.caret = p.primary;
        theme.colors.selection = p.primary.opacity(if p.dark { 0.30 } else { 0.22 });
        theme.colors.ring = p.primary;
        theme.colors.overlay = p.backdrop;

        // Primary
        theme.colors.primary = p.primary;
        theme.colors.primary_hover = primary_hover;
        theme.colors.primary_active = primary_active;
        theme.colors.primary_foreground = p.on_primary;
        theme.colors.button_primary = p.primary;
        theme.colors.button_primary_hover = primary_hover;
        theme.colors.button_primary_active = primary_active;
        theme.colors.button_primary_foreground = p.on_primary;

        // Default button = Qt Outlined (transparent surface + outline border)
        theme.colors.button = p.surface_container;
        theme.colors.button_hover = p.surface_container_high;
        theme.colors.button_active = p.surface_container_highest;
        theme.colors.button_foreground = p.on_surface;

        // Secondary button = Qt Tonal (secondaryContainer / onSecondaryContainer)
        theme.colors.secondary = p.secondary_container;
        theme.colors.secondary_hover = tonal_hover;
        theme.colors.secondary_active = tonal_active;
        theme.colors.secondary_foreground = p.on_secondary_container;
        theme.colors.button_secondary = p.secondary_container;
        theme.colors.button_secondary_hover = tonal_hover;
        theme.colors.button_secondary_active = tonal_active;
        theme.colors.button_secondary_foreground = p.on_secondary_container;

        // Semantic statuses + button states
        theme.colors.info = if p.dark { p.primary } else { p.secondary };
        theme.colors.info_hover = info_hover;
        theme.colors.info_active = info_active;
        theme.colors.info_foreground = if p.dark { p.on_primary } else { p.on_secondary };
        theme.colors.button_info = theme.colors.info;
        theme.colors.button_info_hover = info_hover;
        theme.colors.button_info_active = info_active;
        theme.colors.button_info_foreground = theme.colors.info_foreground;

        theme.colors.success = p.success;
        theme.colors.success_hover = success_hover;
        theme.colors.success_active = success_active;
        theme.colors.success_foreground = if p.dark {
            rgb(0x082817).into()
        } else {
            p.on_primary
        };
        theme.colors.button_success = p.success;
        theme.colors.button_success_hover = success_hover;
        theme.colors.button_success_active = success_active;
        theme.colors.button_success_foreground = theme.colors.success_foreground;

        theme.colors.warning = p.warning;
        theme.colors.warning_hover = warning_hover;
        theme.colors.warning_active = warning_active;
        theme.colors.warning_foreground = if p.dark {
            rgb(0x2B1F04).into()
        } else {
            p.on_primary
        };
        theme.colors.button_warning = p.warning;
        theme.colors.button_warning_hover = warning_hover;
        theme.colors.button_warning_active = warning_active;
        theme.colors.button_warning_foreground = theme.colors.warning_foreground;

        theme.colors.danger = p.error;
        theme.colors.danger_hover = danger_hover;
        theme.colors.danger_active = danger_active;
        theme.colors.danger_foreground = p.on_error;
        theme.colors.button_danger = p.error;
        theme.colors.button_danger_hover = danger_hover;
        theme.colors.button_danger_active = danger_active;
        theme.colors.button_danger_foreground = p.on_error;

        // Controls: Switch, Tabs, Scrollbars, Links, Lists, Charts
        theme.colors.switch = p.surface_container_highest;
        theme.colors.switch_thumb = if p.dark { p.on_surface } else { p.surface };
        theme.colors.tab_bar = p.surface_container;
        theme.colors.tab_bar_segmented = p.surface_container_high;
        theme.colors.tab = p.surface_container;
        theme.colors.tab_foreground = p.on_surface_variant;
        theme.colors.tab_active = p.primary_container;
        theme.colors.tab_active_foreground = p.on_primary_container;
        theme.colors.scrollbar = p.background.opacity(0.0);
        theme.colors.scrollbar_thumb = p.outline.opacity(0.8);
        theme.colors.scrollbar_thumb_hover = p.secondary;
        theme.colors.link = p.primary;
        theme.colors.link_hover = primary_hover;
        theme.colors.link_active = primary_active;
        theme.colors.list = p.surface_container;
        theme.colors.list_even = p.surface_container;
        theme.colors.list_hover = p.surface_container_high;
        theme.colors.list_active = p.primary_container;
        theme.colors.list_active_border = p.primary;
        theme.colors.list_head = p.surface_container_high;
        theme.colors.table = p.surface_container;
        theme.colors.table_even = p.surface_container;
        theme.colors.table_hover = p.surface_container_high;
        theme.colors.table_active = p.primary_container;
        theme.colors.table_active_border = p.primary;
        theme.colors.table_head = p.surface_container_high;
        theme.colors.table_head_foreground = p.on_surface_variant;
        theme.colors.table_row_border = p.outline_variant;
        theme.colors.skeleton = p.surface_container_highest;

        // Charts & Progress gradient (Qt primary -> secondary)
        theme.colors.chart_1 = p.chart_download;
        theme.colors.chart_2 = p.chart_upload;
        theme.colors.chart_grid = p.outline_variant.opacity(0.58);
        theme.colors.progress_bar = p.primary;
        theme.tokens.progress_bar = ThemeToken::new(
            p.primary,
            linear_gradient(
                90.,
                linear_color_stop(p.primary, 0.),
                linear_color_stop(p.secondary, 1.),
            ),
        );

        // Code Editor HighlightTheme aligned with Qt CodeEditor colors
        theme.highlight_theme = build_editor_highlight_theme(mode, &p);
    });
}

fn syntax_style(hex: &str, italic: bool, bold: bool) -> Option<ThemeStyle> {
    let mut obj = serde_json::Map::new();
    obj.insert("color".into(), serde_json::Value::String(hex.to_string()));
    if italic {
        obj.insert(
            "font_style".into(),
            serde_json::Value::String("italic".into()),
        );
    }
    if bold {
        obj.insert("font_weight".into(), serde_json::Value::Number(600.into()));
    }
    serde_json::from_value(serde_json::Value::Object(obj)).ok()
}

fn build_editor_highlight_theme(mode: ThemeMode, p: &NyanPalette) -> Arc<HighlightTheme> {
    let base = match mode {
        ThemeMode::Dark => HighlightTheme::default_dark(),
        ThemeMode::Light => HighlightTheme::default_light(),
    };
    let mut custom = (*base).clone();
    custom.name = if p.dark {
        "Nyan-Q Dark".to_string()
    } else {
        "Nyan-Q Light".to_string()
    };
    custom.appearance = mode;
    custom.style.editor_background = Some(p.background);
    custom.style.editor_foreground = Some(p.on_surface);
    custom.style.editor_gutter_background = Some(p.surface_container);
    custom.style.editor_line_number = Some(p.on_surface_variant);
    custom.style.editor_active_line_number = Some(p.primary);
    custom.style.editor_active_line = Some(p.surface_container_high.opacity(0.67));

    let (kw_hex, str_hex, sec_hex, comment_hex, fg_hex) = if p.dark {
        ("#5CA8FF", "#E8B36A", "#9EC5E2", "#8E8E96", "#F1F1F1")
    } else {
        ("#6B4CC8", "#9A452C", "#2E6F8F", "#625A71", "#1D1A23")
    };
    custom.style.syntax.keyword = syntax_style(kw_hex, false, true);
    custom.style.syntax.property = syntax_style(kw_hex, false, false);
    custom.style.syntax.tag = syntax_style(kw_hex, false, false);
    custom.style.syntax.string = syntax_style(str_hex, false, false);
    custom.style.syntax.string_escape = syntax_style(sec_hex, false, false);
    custom.style.syntax.string_special = syntax_style(str_hex, false, false);
    custom.style.syntax.number = syntax_style(sec_hex, false, false);
    custom.style.syntax.boolean = syntax_style(sec_hex, false, true);
    custom.style.syntax.constant = syntax_style(sec_hex, false, false);
    custom.style.syntax.function = syntax_style(sec_hex, false, false);
    custom.style.syntax.type_ = syntax_style(sec_hex, false, false);
    custom.style.syntax.comment = syntax_style(comment_hex, true, false);
    custom.style.syntax.comment_doc = syntax_style(comment_hex, true, false);
    custom.style.syntax.variable = syntax_style(fg_hex, false, false);
    Arc::new(custom)
}

/// Maps latency tier strictly onto the 4-tier Qt semantic palette
/// (distinguishing slow coral/terracotta from timeout error red).
pub fn delay_semantic_color(tier: DelayTier, theme: &Theme) -> Hsla {
    let p = nyan_palette_for_theme(theme);
    match tier {
        DelayTier::Untested => p.on_surface_variant,
        DelayTier::Timeout => p.error,
        DelayTier::Fast => p.delay_fast,
        DelayTier::Medium => p.delay_medium,
        DelayTier::Slow => p.delay_slow,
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

    let subkey: Vec<u16> =
        OsStr::new("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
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
