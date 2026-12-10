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

#[cfg(test)]
pub(crate) mod test_support {
    use nyanq_core::paths::AppPaths;
    use std::fs::{File, OpenOptions};
    use std::path::Path;

    const LOCK_FILE: &str = "nyanq-app-test-data-dir.lock";

    pub(crate) struct TestDataDir {
        lock: File,
        dir: tempfile::TempDir,
    }

    impl TestDataDir {
        pub(crate) fn new() -> Self {
            let lock_path = std::env::temp_dir().join(LOCK_FILE);
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(lock_path)
                .expect("open test data dir lock");
            lock.lock().expect("lock test data dir");
            let dir = tempfile::tempdir().unwrap();
            AppPaths::set_data_dir_override(dir.path());
            Self { lock, dir }
        }

        pub(crate) fn path(&self) -> &Path {
            self.dir.path()
        }
    }

    impl Drop for TestDataDir {
        fn drop(&mut self) {
            AppPaths::clear_data_dir_override();
            let _ = self.lock.unlock();
        }
    }
}
