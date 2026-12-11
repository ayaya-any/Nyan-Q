#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut install_dir = None;
    let mut data_dir = None;
    let mut quiet = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--install-dir" => install_dir = args.next().map(PathBuf::from),
            "--data-dir" => data_dir = args.next().map(PathBuf::from),
            "--quiet" | "-q" => quiet = true,
            "--help" | "-h" => {
                if !quiet {
                    eprintln!("nyanq-migrate [--install-dir <dir>] [--data-dir <dir>] [--quiet]");
                }
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }

    let install_dir = install_dir.or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(PathBuf::from))
    });
    let install_dir = match install_dir {
        Some(path) => path,
        None => return ExitCode::from(2),
    };
    let log_dir = data_dir
        .clone()
        .unwrap_or_else(|| nyanq_migrate::resolve_data_dir(&install_dir));

    let result = match data_dir {
        Some(path) => nyanq_migrate::migrate_install_with_data_dir(&install_dir, &path),
        None => nyanq_migrate::migrate_install(&install_dir),
    };
    match result {
        Ok(report) => {
            nyanq_migrate::append_log(
                &report.data_dir,
                &format!(
                    "migration ok: already_complete={}, settings={:?}, profiles={:?}, scripts={:?}",
                    report.already_complete, report.settings, report.profiles, report.scripts
                ),
            );
            if !quiet {
                eprintln!(
                    "Nyan-Q 0.2.x data migration completed for {}",
                    report.data_dir.display()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            nyanq_migrate::append_log(&log_dir, &format!("migration failed: {error}"));
            if !quiet {
                eprintln!("Nyan-Q 0.2.x data migration failed: {error}");
            }
            ExitCode::from(1)
        }
    }
}
