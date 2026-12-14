#![cfg(windows)]

use nyanq_core::mihomo_process::MihomoProcess;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn cpu_ms() -> u64 {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    assert_ne!(
        unsafe { GetProcessTimes(GetCurrentProcess(), created, exited, kernel, user) },
        0
    );
    let ticks = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) + u64::from(t.dwLowDateTime);
    (ticks(kernel) + ticks(user)) / 10_000
}

#[test]
fn idle_watcher_does_not_consume_a_cpu_core() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("test.yaml");
    std::fs::write(&cfg, "rules:\n  - MATCH,DIRECT\n").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let process = MihomoProcess::new();
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/mihomo/mihomo.exe");
    process
        .start_direct(&core, tmp.path(), &cfg, port, "isolated-test")
        .unwrap();
    let started = Instant::now();
    let cpu = cpu_ms();
    std::thread::sleep(Duration::from_millis(750));
    let used = cpu_ms() - cpu;
    let elapsed = started.elapsed().as_millis() as u64;
    assert!(process.is_running());
    assert!(process.stop_and_wait(3000));
    println!("CPU: {used} ms, elapsed: {elapsed} ms");
    assert!(used < elapsed / 2);
}
