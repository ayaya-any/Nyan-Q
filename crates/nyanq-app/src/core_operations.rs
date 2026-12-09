use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy)]
pub(crate) struct CoreRequest {
    lifecycle: u64,
    reload: Option<u64>,
}

#[derive(Default)]
pub(crate) struct CoreOperations {
    lifecycle: AtomicU64,
    reload: AtomicU64,
    effects: Mutex<()>,
}

impl CoreOperations {
    pub(crate) fn begin_lifecycle(&self) -> CoreRequest {
        CoreRequest {
            lifecycle: self.lifecycle.fetch_add(1, Ordering::SeqCst) + 1,
            reload: None,
        }
    }

    pub(crate) fn current_lifecycle(&self) -> CoreRequest {
        CoreRequest {
            lifecycle: self.lifecycle.load(Ordering::SeqCst),
            reload: None,
        }
    }

    pub(crate) fn begin_reload(&self) -> CoreRequest {
        CoreRequest {
            reload: Some(self.reload.fetch_add(1, Ordering::SeqCst) + 1),
            ..self.current_lifecycle()
        }
    }

    pub(crate) fn is_current(&self, request: CoreRequest) -> bool {
        request.lifecycle == self.lifecycle.load(Ordering::SeqCst)
            && request
                .reload
                .is_none_or(|rev| rev == self.reload.load(Ordering::SeqCst))
    }

    pub(crate) fn run<T>(&self, request: CoreRequest, action: impl FnOnce() -> T) -> Option<T> {
        let _guard = self.effects.lock().unwrap_or_else(|err| err.into_inner());
        self.is_current(request).then(action)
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
        let old_reload = operations.begin_reload();
        let latest_reload = operations.begin_reload();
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
        let reload = operations.begin_reload();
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
}
