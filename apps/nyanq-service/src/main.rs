#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod runtime;
mod server;
mod windows_service;

use crate::runtime::ServiceRuntime;
use crate::server::ServiceServer;
use nyanq_core::service_protocol::{DEFAULT_PIPE_NAME, is_valid_token, token_path};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == "--service") {
        attach_parent_console_if_needed();
    }
    if args.is_empty() {
        eprintln!(
            "Usage: nyanq-service [--service | --standalone [--pipe <name>] | --install --token-file <path> --owner-sid <sid> | --uninstall]"
        );
        return ExitCode::from(2);
    }

    if args.iter().any(|a| a == "--install") {
        let token_file = arg_value(&args, "--token-file").map(PathBuf::from);
        let owner_sid = arg_value(&args, "--owner-sid");
        match (token_file, owner_sid) {
            (Some(tf), Some(sid)) => {
                #[cfg(windows)]
                {
                    if let Err(e) = windows_service::imp::install(&tf, sid) {
                        eprintln!("install failed: {e}");
                        return ExitCode::from(1);
                    }
                    return ExitCode::SUCCESS;
                }
                #[cfg(not(windows))]
                {
                    let _ = (tf, sid);
                    eprintln!("install is only supported on Windows");
                    return ExitCode::from(1);
                }
            }
            _ => {
                eprintln!("--install requires --token-file and --owner-sid");
                return ExitCode::from(2);
            }
        }
    }

    if args.iter().any(|a| a == "--uninstall") {
        #[cfg(windows)]
        {
            if let Err(e) = windows_service::imp::uninstall() {
                eprintln!("uninstall failed: {e}");
                return ExitCode::from(1);
            }
            return ExitCode::SUCCESS;
        }
        #[cfg(not(windows))]
        return ExitCode::from(1);
    }

    if args.iter().any(|a| a == "--service") {
        #[cfg(windows)]
        {
            if let Err(e) = windows_service::imp::run_as_service() {
                eprintln!("service failed: {e}");
                return ExitCode::from(1);
            }
            return ExitCode::SUCCESS;
        }
        #[cfg(not(windows))]
        return ExitCode::from(1);
    }

    if args.iter().any(|a| a == "--standalone") {
        let pipe = arg_value(&args, "--pipe").unwrap_or(DEFAULT_PIPE_NAME);
        let token = match std::fs::read_to_string(token_path()) {
            Ok(raw) if is_valid_token(raw.trim()) => raw.trim().to_string(),
            _ => {
                eprintln!(
                    "missing or invalid service token at {}",
                    token_path().display()
                );
                return ExitCode::from(1);
            }
        };
        let runtime = Arc::new(ServiceRuntime::new());
        let server = Arc::new(ServiceServer::new(pipe, token, runtime));
        if let Err(e) = server.run_blocking() {
            eprintln!("standalone server failed: {e}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    eprintln!("unknown arguments: {args:?}");
    ExitCode::from(2)
}

#[cfg(windows)]
fn attach_parent_console_if_needed() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        let err = GetStdHandle(STD_ERROR_HANDLE);
        let has_redirected_io = (!out.is_null() && out != INVALID_HANDLE_VALUE)
            || (!err.is_null() && err != INVALID_HANDLE_VALUE);
        if !has_redirected_io {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console_if_needed() {}

fn arg_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::validate_start_paths;
    use nyanq_core::service_protocol::{PROTOCOL_VERSION, ServiceRequest, generate_token};

    #[test]
    fn server_protocol_auth_and_commands() {
        let token = generate_token();
        let runtime = Arc::new(ServiceRuntime::new());
        let srv = ServiceServer::new("test-pipe", token.clone(), runtime);

        // Unauthorized token rejected
        let bad_req = serde_json::to_vec(&ServiceRequest::Ping {
            token: "0".repeat(64),
        })
        .unwrap();
        let bad_resp = srv.handle_raw_frame(&bad_req);
        assert!(!bad_resp.ok);
        assert_eq!(bad_resp.error.as_deref(), Some("未授权"));

        // Valid ping succeeds with protocol v1 and version
        let ping_req = serde_json::to_vec(&ServiceRequest::Ping {
            token: token.clone(),
        })
        .unwrap();
        let ping_resp = srv.handle_raw_frame(&ping_req);
        assert!(ping_resp.ok);
        assert_eq!(ping_resp.protocol, PROTOCOL_VERSION);
        assert_eq!(ping_resp.version.as_deref(), Some(nyanq_core::VERSION));

        // Status returns not running initially
        let st_req = serde_json::to_vec(&ServiceRequest::Status { since: 0, token }).unwrap();
        let st_resp = srv.handle_raw_frame(&st_req);
        assert!(st_resp.ok);
        assert_eq!(st_resp.running, Some(false));
        assert_eq!(st_resp.next, Some(0));
    }

    #[test]
    fn path_validation_blocks_unc_outside_and_non_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.yaml");
        std::fs::write(&cfg, "proxies: []\n").unwrap();
        assert!(
            validate_start_paths(&cfg.to_string_lossy(), &dir.path().to_string_lossy(), 9090)
                .is_ok()
        );

        // UNC rejected
        assert!(
            validate_start_paths(
                r"\\server\share\a.yaml",
                &dir.path().to_string_lossy(),
                9090
            )
            .is_err()
        );

        // Non-yaml rejected
        let txt = dir.path().join("config.txt");
        std::fs::write(&txt, "hi").unwrap();
        assert!(
            validate_start_paths(&txt.to_string_lossy(), &dir.path().to_string_lossy(), 9090)
                .is_err()
        );

        // Config outside data dir rejected
        let other = tempfile::tempdir().unwrap();
        let outside = other.path().join("config.yaml");
        std::fs::write(&outside, "proxies: []\n").unwrap();
        assert!(
            validate_start_paths(
                &outside.to_string_lossy(),
                &dir.path().to_string_lossy(),
                9090
            )
            .is_err()
        );
    }
}
