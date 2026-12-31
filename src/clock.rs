//! The moment, as the rules that depend on it read it.
//!
//! An instance has one [`Clock`], carried in `AppState` and handed to what it
//! starts. A rule with a deadline (a transfer link's five minutes, the daily
//! update check) asks it instead of the system, so a test can move the whole
//! instance forward and see the rule change. Outside tests it is the system
//! clock and nothing else.
//!
//! What does not read it, so a test cannot move it: waits and rate limits,
//! which run on `std::time::Instant` or Tokio's timer, but for the wait after
//! wrong guesses, which does read it; the managed-Git poll
//! countdown, which reads the system clock (`git/managed_task.rs`); and the
//! dates of notes and files with what counts from them, a saved query's
//! `today()` and the statistics' months.

use std::time::SystemTime;
#[cfg(test)]
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

/// The instance's clock. Clones share it.
#[derive(Clone, Default)]
pub struct Clock {
    /// The moment a test set, or `None` for the system clock.
    #[cfg(test)]
    set: Option<Arc<Mutex<SystemTime>>>,
}

impl Clock {
    pub fn now(&self) -> SystemTime {
        #[cfg(test)]
        if let Some(set) = &self.set {
            return *set.lock().expect("test clock");
        }
        SystemTime::now()
    }

    /// A clock that stands still at `moment` until [`Self::advance`].
    #[cfg(test)]
    pub(crate) fn stopped_at(moment: SystemTime) -> Self {
        Self {
            set: Some(Arc::new(Mutex::new(moment))),
        }
    }

    /// Move a stopped clock forward, for every clone of it.
    #[cfg(test)]
    pub(crate) fn advance(&self, by: Duration) {
        let set = self.set.as_ref().expect("only a stopped clock moves");
        *set.lock().expect("test clock") += by;
    }

    /// Set a stopped clock right after it ran ahead, for every clone of it.
    #[cfg(test)]
    pub(crate) fn turn_back(&self, by: Duration) {
        let set = self.set.as_ref().expect("only a stopped clock moves");
        *set.lock().expect("test clock") -= by;
    }
}
