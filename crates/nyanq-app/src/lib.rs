pub mod assets;
pub mod connections;
mod core_operations;
pub mod dashboard;
pub mod editor;
pub mod logs;
pub mod profiles;
pub mod proxies;
pub mod rules;
pub mod scripts;
pub mod settings;
pub mod shell;
pub mod single_instance;
pub mod state;
pub mod theme;
pub mod tray;
pub mod ui;

use gpui_kit::App;

/// Initializes GPUI Kit, Simplified Chinese locale, Nyan-Q theme, and global keybindings.
pub fn init_nyanq(theme_mode: &str, cx: &mut App) {
    gpui_kit::init(cx);
    gpui_kit::component::set_locale("zh-CN");
    theme::apply_app_theme(theme_mode, None, cx);
    shell::bind_shell_keys(cx);
    editor::bind_editor_keys(cx);
}
