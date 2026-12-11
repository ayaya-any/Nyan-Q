use nyanq_core::paths::AppPaths;
use std::fs::{File, OpenOptions};
use std::path::Path;

const LOCK_FILE: &str = "nyanq-app-test-data-dir.lock";

pub struct TestDataDir {
    lock: File,
    #[allow(dead_code)]
    dir: tempfile::TempDir,
}

impl TestDataDir {
    pub fn new() -> Self {
        let lock_path = std::env::temp_dir().join(LOCK_FILE);
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .expect("open test data dir lock");
        lock.lock().expect("lock test data dir");
        let dir = tempfile::tempdir().expect("create isolated Nyan-Q data directory");
        AppPaths::set_data_dir_override(dir.path());
        Self { lock, dir }
    }

    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for TestDataDir {
    fn drop(&mut self) {
        AppPaths::clear_data_dir_override();
        let _ = self.lock.unlock();
    }
}
