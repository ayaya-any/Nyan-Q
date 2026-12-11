use nyanq_core::formatters::write_file_atomic;
use nyanq_core::mihomo_api::MihomoApi;
use nyanq_core::mihomo_process::MihomoProcess;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use tokio::sync::watch;

#[derive(Clone, Copy)]
pub(crate) struct CoreRequest {
    lifecycle: u64,
    update: Option<u64>,
}

pub(crate) struct CoreOperations {
    lifecycle: watch::Sender<u64>,
    update: AtomicU64,
    effects: Mutex<Option<CoreSession>>,
    mixed_port: AtomicU32,
}

pub(crate) struct CoreSession {
    pub executable: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub runtime_path: PathBuf,
    pub controller_port: u16,
    pub secret: String,
    pub mixed_port: u16,
    pub yaml: String,
    pub mode_override: Option<String>,
}

impl CoreSession {
    pub(crate) fn api(&self) -> MihomoApi {
        MihomoApi::new(self.controller_port, self.secret.clone())
    }

    pub(crate) fn launch(&self, process: &MihomoProcess) -> Result<(), String> {
        write_file_atomic(&self.runtime_path, self.yaml.as_bytes())
            .map_err(|error| format!("写入运行时配置失败：{error}"))?;
        if let Some(executable) = &self.executable {
            process.start_direct(
                executable,
                &self.data_dir,
                &self.runtime_path,
                self.controller_port,
                &self.secret,
            )?;
        } else {
            process.start_via_service(
                &self.data_dir,
                &self.runtime_path,
                self.controller_port,
                &self.secret,
            )?;
        }
        Ok(())
    }
}

impl Default for CoreOperations {
    fn default() -> Self {
        Self {
            lifecycle: watch::Sender::new(0),
            update: AtomicU64::new(0),
            effects: Mutex::new(None),
            mixed_port: AtomicU32::new(u32::MAX),
        }
    }
}

impl CoreOperations {
    pub(crate) fn begin_lifecycle(&self) -> CoreRequest {
        self.lifecycle.send_modify(|revision| *revision += 1);
        self.current_lifecycle()
    }

    pub(crate) fn current_lifecycle(&self) -> CoreRequest {
        CoreRequest {
            lifecycle: *self.lifecycle.borrow(),
            update: None,
        }
    }

    pub(crate) fn begin_update(&self) -> CoreRequest {
        CoreRequest {
            update: Some(self.update.fetch_add(1, Ordering::SeqCst) + 1),
            ..self.current_lifecycle()
        }
    }

    pub(crate) fn is_current(&self, request: CoreRequest) -> bool {
        self.is_current_lifecycle(request)
            && request
                .update
                .is_none_or(|rev| rev == self.update.load(Ordering::SeqCst))
    }

    pub(crate) fn is_current_lifecycle(&self, request: CoreRequest) -> bool {
        request.lifecycle == *self.lifecycle.borrow()
    }

    pub(crate) fn mixed_port(&self) -> Option<u16> {
        u16::try_from(self.mixed_port.load(Ordering::Acquire)).ok()
    }

    pub(crate) fn run<T>(&self, request: CoreRequest, action: impl FnOnce() -> T) -> Option<T> {
        self.with_session(request, |_| action())
    }

    pub(crate) fn with_session<T>(
        &self,
        request: CoreRequest,
        action: impl FnOnce(&mut Option<CoreSession>) -> T,
    ) -> Option<T> {
        let mut session = self.effects.lock().unwrap_or_else(|err| err.into_inner());
        self.is_current(request).then(|| {
            let result = action(&mut session);
            let port = session
                .as_ref()
                .map_or(u32::MAX, |session| u32::from(session.mixed_port));
            self.mixed_port.store(port, Ordering::Release);
            result
        })
    }

    pub(crate) async fn until_lifecycle_changes<T>(
        &self,
        request: CoreRequest,
        work: impl Future<Output = T>,
    ) -> Option<T> {
        let mut lifecycle = self.lifecycle.subscribe();
        if *lifecycle.borrow_and_update() != request.lifecycle {
            return None;
        }
        tokio::select! {
            biased;
            _ = lifecycle.changed() => None,
            result = work => Some(result),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn newer_requests_invalidate_obsolete_work() {
        let operations = CoreOperations::default();
        let start = operations.begin_lifecycle();
        let old_reload = operations.begin_update();
        let latest_reload = operations.begin_update();
        assert!(operations.is_current(start));
        assert!(
            operations
                .run(old_reload, || panic!("stale reload ran"))
                .is_none()
        );
        assert_eq!(operations.run(latest_reload, || 1), Some(1));

        let restart = operations.begin_lifecycle();
        assert!(!operations.is_current(start));
        assert!(!operations.is_current(latest_reload));
        let stop = operations.begin_lifecycle();
        assert!(!operations.is_current(restart));
        assert_eq!(operations.run(stop, || 2), Some(2));
    }

    #[test]
    fn stop_runs_after_an_in_flight_reload() {
        let operations = CoreOperations::default();
        let events = Mutex::new(Vec::new());
        let reload = operations.begin_update();
        let (entered, wait_for_reload) = mpsc::channel();
        let (release, resume_reload) = mpsc::channel();
        thread::scope(|scope| {
            let operations = &operations;
            let events = &events;
            scope.spawn(move || {
                operations.run(reload, || {
                    entered.send(()).unwrap();
                    resume_reload.recv().unwrap();
                    events.lock().unwrap().push("reload");
                });
            });
            wait_for_reload.recv().unwrap();
            let stop = operations.begin_lifecycle();
            scope.spawn(move || operations.run(stop, || events.lock().unwrap().push("stop")));
            release.send(()).unwrap();
        });
        assert_eq!(*events.lock().unwrap(), ["reload", "stop"]);
    }

    #[tokio::test]
    async fn quitting_interrupts_controller_io_but_a_new_update_waits_its_turn() {
        let operations = CoreOperations::default();
        let reload = operations.begin_update();
        let work = operations.until_lifecycle_changes(reload, std::future::pending::<()>());
        tokio::pin!(work);
        assert!(futures_util::poll!(&mut work).is_pending());
        operations.begin_update();
        assert!(futures_util::poll!(&mut work).is_pending());

        operations.begin_lifecycle();
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(1), work)
                .await
                .unwrap(),
            None
        );
    }
}
