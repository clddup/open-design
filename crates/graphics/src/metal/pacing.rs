use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_millis(250);

enum State {
    Submitted,
    Waiting(Box<dyn FnOnce() + Send>),
    Retired,
}

pub(super) struct Flight {
    started: Instant,
    state: Mutex<State>,
}

impl Flight {
    pub(super) fn retire(&self) {
        let previous = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *state, State::Retired)
        };
        if let State::Waiting(wake) = previous {
            wake();
        }
    }
}

// Keep one drawable rendering while the previous one waits for the compositor.
#[derive(Default)]
pub(super) struct Pacer {
    older: Option<Arc<Flight>>,
    newer: Option<Arc<Flight>>,
}

impl Pacer {
    pub(super) fn submitted(&mut self, now: Instant) -> Arc<Flight> {
        let flight = Arc::new(Flight {
            started: now,
            state: Mutex::new(State::Submitted),
        });
        self.older = self.newer.replace(flight.clone());
        flight
    }

    pub(super) fn defer(
        &self,
        now: Instant,
        visible: bool,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<Duration> {
        if !visible && self.newer.is_some() {
            return Some(RETRY);
        }
        let flight = self.older.as_ref()?;
        // A missing callback after a display transition cannot stall the next frame forever.
        let timeout = RETRY.checked_sub(now.saturating_duration_since(flight.started))?;
        let mut state = flight.state.lock().unwrap_or_else(|e| e.into_inner());
        match *state {
            State::Retired => return None,
            State::Submitted => *state = State::Waiting(Box::new(wake)),
            State::Waiting(_) => {}
        }
        Some(timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn coalesces_until_oldest_retires_and_does_not_wake_idle_frames() {
        let mut pacer = Pacer::default();
        let now = Instant::now();
        let (tx, rx) = mpsc::channel();
        let first = pacer.submitted(now);
        assert_eq!(pacer.defer(now, true, || panic!()), None);
        let second = pacer.submitted(now);
        assert_eq!(
            pacer.defer(now, true, move || tx.send(()).unwrap()),
            Some(RETRY)
        );
        assert_eq!(pacer.defer(now, true, || panic!()), Some(RETRY));
        second.retire();
        assert!(rx.try_recv().is_err());
        first.retire();
        assert_eq!(rx.try_recv(), Ok(()));
        first.retire();
        assert!(rx.try_recv().is_err());
        assert_eq!(pacer.defer(now, true, || panic!()), None);
    }

    #[test]
    fn occlusion_and_missing_or_late_callbacks_do_not_stall_new_frames() {
        let mut pacer = Pacer::default();
        let now = Instant::now();
        let retry = now + RETRY + Duration::from_millis(1);
        assert_eq!(pacer.defer(now, false, || panic!()), None);
        let lost = pacer.submitted(now);
        assert_eq!(pacer.defer(now, false, || panic!()), Some(RETRY));
        assert_eq!(pacer.defer(now, true, || panic!()), None);
        let second = pacer.submitted(now + Duration::from_millis(10));
        assert_eq!(pacer.defer(retry, true, || panic!()), None);
        pacer.submitted(retry);
        lost.retire();
        assert!(pacer.defer(retry, true, || {}).is_some());
        second.retire();
        assert_eq!(pacer.defer(retry, true, || panic!()), None);
    }
}
