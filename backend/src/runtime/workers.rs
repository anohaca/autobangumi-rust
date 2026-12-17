use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone)]
pub(super) struct StopSignal {
    inner: Arc<(Mutex<bool>, Condvar)>,
}

impl StopSignal {
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    pub(super) fn stop(&self) {
        let (lock, condvar) = &*self.inner;
        let mut stopped = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *stopped = true;
        condvar.notify_all();
    }

    pub(super) fn reset(&self) {
        let (lock, _) = &*self.inner;
        let mut stopped = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *stopped = false;
    }

    pub(super) fn is_set(&self) -> bool {
        let (lock, _) = &*self.inner;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn wait(&self, seconds: u64) -> bool {
        let (lock, condvar) = &*self.inner;
        let stopped = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *stopped {
            return true;
        }
        let (stopped, _) = condvar
            .wait_timeout(stopped, Duration::from_secs(seconds))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *stopped
    }
}

impl Default for StopSignal {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProgramState {
    Stopped,
    Starting,
    Running,
    Stopping,
}

pub(super) struct RuntimeWorkers {
    pub(super) state: ProgramState,
    pub(super) stop: StopSignal,
    pub(super) rss: Option<JoinHandle<()>>,
    pub(super) rename: Option<JoinHandle<()>>,
    pub(super) rss_expected: bool,
    pub(super) rename_expected: bool,
}

impl RuntimeWorkers {
    pub(super) fn is_healthy(&self) -> bool {
        self.state == ProgramState::Running
            && (!self.rss_expected
                || self
                    .rss
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished()))
            && (!self.rename_expected
                || self
                    .rename
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished()))
    }
}

impl Default for RuntimeWorkers {
    fn default() -> Self {
        Self {
            state: ProgramState::Stopped,
            stop: StopSignal::default(),
            rss: None,
            rename: None,
            rss_expected: false,
            rename_expected: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_signal_supports_wait_stop_and_reset() {
        let signal = StopSignal::new();
        assert!(!signal.is_set());
        assert!(!signal.wait(0));

        signal.stop();
        assert!(signal.is_set());
        assert!(signal.wait(1));

        signal.reset();
        assert!(!signal.is_set());
        assert!(!StopSignal::default().is_set());
    }

    #[test]
    fn worker_state_reports_health_from_expected_handles() {
        let mut workers = RuntimeWorkers::default();
        assert!(!workers.is_healthy());

        workers.state = ProgramState::Running;
        assert!(workers.is_healthy());

        workers.rss_expected = true;
        assert!(!workers.is_healthy());
    }
}
