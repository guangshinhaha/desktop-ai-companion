//! The one gate every background model call passes (#175, TD 2E and 2F "Limits"). Sync (#174, #176, #177)
//! and the relay (#268) call [`Gate::model_call`] around the call to the model adapter and make none
//! another way. It checks the stop switch and the daily cap in one store transaction before the call,
//! hands the call a probe it can poll to end early, and checks the switch again afterwards, so a reply that
//! arrives after the switch was thrown is thrown away and never used. Any failure to read the store is a
//! refusal. Prototype build only. Chat is the officer's own turn, not background work, and is not counted.

use crate::store::{Spend, Store, DAILY_SYNC_CAP};

/// Why a background model call was not made, or its reply was not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The stop switch is on (or was thrown while the call ran).
    Stopped,
    /// Today's calls are used. Extraction waits until `resumes_at` (unix seconds).
    Capped { resumes_at: i64 },
    /// The store could not be read, so nothing could be checked.
    Store,
}

pub struct Gate {
    open: Box<dyn Fn() -> Result<Store, ()> + Send + Sync>,
    cap: u32,
}

impl Gate {
    /// A gate over the store `open` returns, with a daily cap of `cap`. The app uses [`Gate::device`].
    pub fn new(open: impl Fn() -> Result<Store, ()> + Send + Sync + 'static, cap: u32) -> Gate {
        Gate { open: Box::new(open), cap }
    }

    /// The app's gate: the default cap over the store `open` returns.
    pub fn device(open: impl Fn() -> Result<Store, ()> + Send + Sync + 'static) -> Gate {
        Gate::new(open, DAILY_SYNC_CAP)
    }

    /// Whether the switch is on now, or has been thrown since `epoch` was read. A store that cannot be read
    /// says stop.
    fn stopped(&self, epoch: Option<i64>) -> bool {
        match (self.open)() {
            Ok(store) => !matches!(store.paused(), Ok(false)) || epoch.is_some_and(|e| store.pause_epoch().map_or(true, |now| now != e)),
            Err(()) => true,
        }
    }

    /// Makes one background model call at `now`. `call` runs only when the switch is off and the day has a
    /// call left, and is handed `stopped()`: true once the switch has been thrown, for a long call to end early.
    /// If the switch was thrown while `call` ran, its result is dropped and `Stopped` returned.
    pub fn model_call<T>(&self, now: i64, call: impl FnOnce(&dyn Fn() -> bool) -> T) -> Result<T, Refused> {
        let mut store = (self.open)().map_err(|()| Refused::Store)?;
        // Read before the call is counted: a switch thrown from here on stops it, even if it goes off again.
        let epoch = store.pause_epoch().map_err(|_| Refused::Store)?;
        match store.spend_sync_call(now, self.cap) {
            Ok(Spend::Allowed { .. }) => {}
            Ok(Spend::Stopped) => return Err(Refused::Stopped),
            Ok(Spend::Capped { resumes_at }) => return Err(Refused::Capped { resumes_at }),
            Err(_) => return Err(Refused::Store),
        }
        drop(store);
        let out = call(&|| self.stopped(Some(epoch)));
        if self.stopped(Some(epoch)) {
            return Err(Refused::Stopped);
        }
        Ok(out)
    }

    /// The limits as the settings screen reads them.
    pub fn view(&self, now: i64) -> Result<serde_json::Value, Refused> {
        let store = (self.open)().map_err(|()| Refused::Store)?;
        store.background_view_json(now, self.cap).map_err(|_| Refused::Store)
    }
}
