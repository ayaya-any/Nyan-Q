#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use gpui_kit::component::TitleBar;
use gpui_kit::{
    AppContext as _, Bounds, Pixels, Point, Size, TaskExt as _, WindowBounds, WindowOptions, px,
};
use nyanq_app::assets::{NyanAssets, STARTER_YAML};
use nyanq_app::init_nyanq;
use nyanq_app::shell::{MainWindow, NavPage};
use nyanq_app::single_instance::SingleInstanceGuard;
use nyanq_app::state::AppState;
use nyanq_core::mihomo_api::MihomoApi;
use nyanq_core::mihomo_process::MihomoProcess;
use nyanq_core::paths::{APP_NAME, AppPaths};
use nyanq_core::profile_store::ProfileStore;
use nyanq_core::service_protocol::{ServiceClient, ServiceInstaller, token_path};
use nyanq_core::settings::SettingsStore;
use nyanq_core::types::{AppSettings, ProfileKind};
use nyanq_scripting::pipeline::{ConfigComposer, PipelineRequest};
use nyanq_scripting::repository::ScriptRepository;
use nyanq_scripting::types::{ScriptExecutionLimits, ScriptSourceKind};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
struct CliArgs {
    demo: bool,
    smoke_test: bool,
    page: Option<NavPage>,
    theme: Option<String>,
    autostart: bool,
    start_hidden: bool,
    data_dir: Option<PathBuf>,
    enable_tun: bool,
    relaunch_elevated: bool,
}

fn parse_cli() -> CliArgs {
    let mut args = CliArgs::default();
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < raw.len() {
        let cur = raw[i].as_str();
        match cur {
            "--demo" => args.demo = true,
            "--smoke-test" => args.smoke_test = true,
            "--autostart" => args.autostart = true,
            "--start-hidden" => args.start_hidden = true,
            "--enable-tun" => args.enable_tun = true,
            "--relaunch-elevated" => args.relaunch_elevated = true,
            "--page" => {
                if let Some(v) = raw.get(i + 1) {
                    args.page = NavPage::from_cli(v);
                    i += 1;
                }
            }
            "--theme" => {
                if let Some(v) = raw.get(i + 1) {
                    args.theme = Some(v.clone());
                    i += 1;
                }
            }
            "--data-dir" => {
                if let Some(v) = raw.get(i + 1) {
                    args.data_dir = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            _ => {
                if let Some(v) = cur.strip_prefix("--page=") {
                    args.page = NavPage::from_cli(v);
                } else if let Some(v) = cur.strip_prefix("--theme=") {
                    args.theme = Some(v.to_string());
                } else if let Some(v) = cur.strip_prefix("--data-dir=") {
                    args.data_dir = Some(PathBuf::from(v));
                }
            }
        }
        i += 1;
    }
    args
}

fn startup_geometry(
    restored: Option<Bounds<Pixels>>,
    work_area: Option<Bounds<Pixels>>,
) -> (Bounds<Pixels>, Size<Pixels>) {
    let preferred = Size::new(px(1360.), px(860.));
    let minimum = Size::new(px(1100.), px(720.));

    let Some(area) = work_area.filter(|area| area.size.width > px(0.) && area.size.height > px(0.))
    else {
        let bounds = restored.map_or_else(
            || Bounds::new(Point::new(px(100.), px(64.)), preferred),
            |bounds| Bounds::new(bounds.origin, bounds.size.max(&minimum)),
        );
        return (bounds, minimum);
    };

    // Qt leaves 30px at each side and 40px above and below the initial window.
    let inset_size = (area.size - Size::new(px(60.), px(80.)))
        .max(&Size::new(px(1.), px(1.)))
        .min(&area.size);
    let preferred = preferred.min(&inset_size);
    let minimum = minimum.min(&preferred);

    let Some(saved) = restored.filter(|bounds| bounds.intersects(&area)) else {
        return (
            Bounds::new(area.center() - preferred.center(), preferred),
            minimum,
        );
    };

    let too_wide = saved.size.width >= area.size.width;
    let too_tall = saved.size.height >= area.size.height;
    let size = Size::new(
        if too_wide {
            preferred.width
        } else {
            saved.size.width.max(minimum.width)
        },
        if too_tall {
            preferred.height
        } else {
            saved.size.height.max(minimum.height)
        },
    );
    let centered = area.center() - size.center();
    let origin = Point::new(
        if too_wide { centered.x } else { saved.origin.x },
        if too_tall { centered.y } else { saved.origin.y },
    )
    .clamp(
        &area.origin,
        &(area.bottom_right() - Point::new(size.width, size.height)),
    );
    (Bounds::new(origin, size), minimum)
}

#[cfg(test)]
mod startup_geometry_tests {
    use super::startup_geometry;
    use gpui_kit::{Bounds, Pixels, point, px, size};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn first_launch_centers_a_window_on_a_small_work_area() {
        let desktop = rect(0., 40., 1366., 728.);
        let (bounds, minimum) = startup_geometry(None, Some(desktop));
        assert_eq!(bounds, rect(30., 80., 1306., 648.));
        assert_eq!(minimum, size(px(1100.), px(648.)));

        let scaled_desktop = rect(0., 0., 1024., 688.);
        let (bounds, minimum) = startup_geometry(None, Some(scaled_desktop));
        assert_eq!(bounds, rect(30., 40., 964., 608.));
        assert_eq!(minimum, bounds.size);
    }

    #[test]
    fn first_launch_keeps_the_preferred_size_on_a_large_work_area() {
        let desktop = rect(-1920., 48., 1920., 1032.);
        let (bounds, minimum) = startup_geometry(None, Some(desktop));
        assert_eq!(bounds, rect(-1640., 134., 1360., 860.));
        assert_eq!(minimum, size(px(1100.), px(720.)));
    }

    #[test]
    fn restores_existing_windows_and_recovers_offscreen_or_full_height_bounds() {
        let desktop = rect(0., 0., 1440., 860.);
        let saved = rect(100., 50., 1200., 760.);
        assert_eq!(startup_geometry(Some(saved), Some(desktop)).0, saved);

        let oversized = rect(250., 0., 1200., 900.);
        assert_eq!(
            startup_geometry(Some(oversized), Some(desktop)).0,
            rect(240., 40., 1200., 780.),
        );

        let disconnected = rect(1800., 0., 1200., 760.);
        assert_eq!(
            startup_geometry(Some(disconnected), Some(desktop)).0,
            startup_geometry(None, Some(desktop)).0,
        );
    }
}

fn main() {
    let cli = parse_cli();

    if cli.smoke_test {
        attach_parent_console_if_needed();
        let code = run_smoke_test();
        std::process::exit(code);
    }

    // Hold temp dir alive for demo mode
    let _demo_temp = if cli.demo {
        let tmp = tempfile::tempdir().expect("create demo temp dir");
        AppPaths::set_data_dir_override(tmp.path().to_path_buf());
        Some(tmp)
    } else {
        if let Some(dir) = cli.data_dir.clone() {
            AppPaths::set_data_dir_override(dir);
        }
        None
    };

    let _ = AppPaths::ensure_directories();

    // Single-instance check (skipped in --demo)
    let single_instance = if cli.demo {
        None
    } else {
        let wait_ms = if cli.relaunch_elevated { 3000 } else { 0 };
        match SingleInstanceGuard::acquire(wait_ms) {
            Some(guard) => Some(Arc::new(guard)),
            None => return,
        }
    };

    let mut initial_settings = SettingsStore::default_store().load();
    if cli.enable_tun {
        initial_settings.tun_enabled = true;
        if !cli.demo {
            let _ = SettingsStore::default_store().save(&initial_settings);
        }
    }
    let effective_theme = cli
        .theme
        .as_deref()
        .map(nyanq_core::settings::normalize_theme)
        .unwrap_or_else(|| initial_settings.theme.clone());
    let initial_page = cli.page.unwrap_or(NavPage::Dashboard);
    let start_hidden = !cli.demo
        && (cli.start_hidden || (cli.autostart && initial_settings.start_minimized));

    let restored = SettingsStore::default_store()
        .load_window_bounds()
        .filter(|&(x, y, w, h)| [x, y, w, h].into_iter().all(f32::is_finite))
        .map(|(x, y, w, h)| Bounds::new(Point::new(px(x), px(y)), Size::new(px(w), px(h))));

    gpui_kit::application()
        .with_assets(NyanAssets)
        .run(move |cx| {
            init_nyanq(&effective_theme, cx);

            let app_state = cx.new(|cx| {
                let mut s = AppState::new(cli.demo, false, cx);
                if let Some(t) = &cli.theme {
                    s.settings.theme = nyanq_core::settings::normalize_theme(t);
                }
                if cli.enable_tun {
                    s.settings.tun_enabled = true;
                }
                s
            });

            let display = restored
                .and_then(|bounds| {
                    let center = bounds.center();
                    cx.displays()
                        .into_iter()
                        .find(|display| display.bounds().contains(&center))
                })
                .or_else(|| cx.primary_display());
            let (bounds, minimum) = startup_geometry(
                restored,
                display.as_ref().map(|display| display.visible_bounds()),
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(minimum),
                display_id: display.map(|display| display.id()),
                show: !start_hidden,
                ..TitleBar::window_options()
            };

            let app_for_win = app_state.clone();
            let enable_tray = !cli.demo;
            let guard = single_instance.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title(APP_NAME);
                if start_hidden {
                    app_for_win.update(cx, |s, cx| s.set_window_visible(false, cx));
                }
                cx.new(|cx| {
                    MainWindow::new(app_for_win, initial_page, enable_tray, guard, window, cx)
                })
            })
            .detach_and_log_err(cx);

            // Auto-start Mihomo core when an active profile exists (non-demo mode)
            if !cli.demo {
                let should_auto_start = app_state
                    .read(cx)
                    .profiles
                    .active_profile()
                    .is_some();
                if should_auto_start {
                    let tun_enabled = app_state.read(cx).settings.tun_enabled;
                    if tun_enabled
                        && !SettingsStore::is_elevated()
                        && (!token_path().is_file() || !ServiceClient::is_available())
                    {
                        // Attempt silent helper availability wait / install before starting
                        let app_c = app_state.clone();
                        cx.spawn(async move |cx| {
                            let ok = cx
                                .background_spawn(async move {
                                    ServiceClient::wait_until_available(1500)
                                        || ServiceInstaller::install().is_ok()
                                })
                                .await;
                            app_c.update(cx, |s, cx| {
                                if !ok {
                                    s.settings.tun_enabled = false;
                                    let _ = SettingsStore::default_store().save(&s.settings);
                                }
                                s.start_core(cx);
                            });
                        })
                        .detach();
                    } else {
                        app_state.update(cx, |s, cx| s.start_core(cx));
                    }
                }
            }
        });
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

fn free_loopback_port() -> Option<u16> {
    TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
}

/// Headless end-to-end verification against local `mihomo.exe`:
/// imports starter YAML + test JS script, composes runtime config, starts Mihomo,
/// queries `/version`, `/proxies`, `/rules`, patches mode, hot-reloads config, and stops cleanly.
fn run_smoke_test() -> i32 {
    let Some(core_path) = AppPaths::resolve_core_path("") else {
        eprintln!("[smoke-test] SKIP: mihomo.exe not found");
        return 2;
    };
    let tmp = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[smoke-test] FAIL: tempdir error: {e}");
            return 1;
        }
    };
    AppPaths::set_data_dir_override(tmp.path().to_path_buf());
    if let Err(e) = AppPaths::ensure_directories() {
        eprintln!("[smoke-test] FAIL: ensure_directories: {e}");
        return 1;
    }

    let mixed_port = free_loopback_port().unwrap_or(17890);
    let controller_port = free_loopback_port().unwrap_or(19090);
    let settings = AppSettings {
        mixed_port,
        controller_port,
        tun_enabled: false,
        system_proxy_enabled: false,
        secret: "smoke-test-secret-0123456789abcdef".to_string(),
        ..AppSettings::default()
    };

    let mut profiles = ProfileStore::open_default();
    let profile = match profiles.import_raw_content(
        "SmokeTest",
        STARTER_YAML.as_bytes(),
        ProfileKind::Local,
        "",
        0,
        None,
    ) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[smoke-test] FAIL: import starter.yaml: {e}");
            return 1;
        }
    };

    let mut scripts = ScriptRepository::open_default();
    let js_code = r#"
function main(config, profileName) {
  config.rules = Array.isArray(config.rules) ? config.rules : [];
  config.rules.unshift("DOMAIN-SUFFIX,smoke-test.nyanq,DIRECT");
  return config;
}
"#;
    if let Err(e) = scripts.create_script(
        "smoke-override",
        js_code,
        ScriptSourceKind::Local,
        "",
        "",
        true,
        "",
        "",
    ) {
        eprintln!("[smoke-test] FAIL: create script: {e}");
        return 1;
    }

    let raw_yaml = profiles.read_config_content(&profile.id).unwrap();
    let runtime_cfg = AppPaths::runtime_config_file();
    let candidate_cfg = AppPaths::candidate_config_file();
    let req = PipelineRequest {
        raw_yaml,
        profile_name: profile.name.clone(),
        settings: settings.clone(),
        steps: scripts.resolve_steps(&profile.id),
        limits: ScriptExecutionLimits::default(),
        stop_on_error: true,
        apply_client_settings: true,
        compute_diff: true,
    };
    let compose = ConfigComposer::compose_and_commit(
        req,
        &candidate_cfg,
        &runtime_cfg,
        Some((&core_path, &AppPaths::data_dir(), 20_000)),
        None,
    );
    if !compose.ok {
        eprintln!("[smoke-test] FAIL: compose_and_commit: {}", compose.error);
        return 1;
    }

    let proc = MihomoProcess::new();
    if let Err(e) = proc.start_direct(
        &core_path,
        &AppPaths::data_dir(),
        &runtime_cfg,
        controller_port,
        &settings.secret,
    ) {
        eprintln!("[smoke-test] FAIL: start_direct: {e}");
        return 1;
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");
    let api = MihomoApi::new(controller_port, settings.secret.clone());

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut version = None;
    while Instant::now() < deadline {
        if let Ok((v, _)) = rt.block_on(api.get_version()) {
            version = Some(v);
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let Some(ver) = version else {
        proc.stop_and_wait(3000);
        eprintln!("[smoke-test] FAIL: Mihomo controller did not become ready");
        return 1;
    };

    let proxies_ok = rt.block_on(api.get_proxies()).is_ok();
    let rules = rt.block_on(api.get_rules()).unwrap_or_default();
    let has_script_rule = rules.iter().any(|r| r.payload == "smoke-test.nyanq");
    let mode_ok = rt.block_on(api.patch_mode("global")).is_ok();
    let reload_ok = rt.block_on(api.reload_config(&runtime_cfg)).is_ok();
    let stopped = proc.stop_and_wait(4000);

    if !proxies_ok || !has_script_rule || !mode_ok || !reload_ok || !stopped {
        eprintln!(
            "[smoke-test] FAIL: proxies={proxies_ok} script_rule={has_script_rule} mode={mode_ok} reload={reload_ok} stopped={stopped}"
        );
        return 1;
    }

    println!(
        "[smoke-test] PASS: Mihomo {ver}, rules={}, script override verified, reload & shutdown clean",
        rules.len()
    );
    0
}
