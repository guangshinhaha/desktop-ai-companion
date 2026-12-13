//! The run path of a scheduled assistant task (#261, decision 0023). Prototype build only. A schedule the officer
//! confirmed counts as the officer starting the task, so a due occurrence is started the way Start starts a task:
//! through [`assistant::begin`], the one place a `UserStart` is made, with the store's [`Claim`] where the button
//! would be. The draft goes through [`background::Gate::model_call`], the one gate every background model call
//! passes, so the stop switch and the daily cap apply. A run makes a draft and nothing else: this file imports no
//! network, process, file, notification, executor or approval code (a test reads it), so a run cannot send or
//! change anything outside the app, and a step that needs an approval has no way to be answered here.
//! Nothing here starts a timer: a run is claimed by an event the app already has (launch, wake, the canvas
//! opening, an item changing) or by a click on the reminder the operating system held (decision 0010).
//! Item text is personal data: no error or audit record here carries it.

use crate::assistant;
use crate::background::{Gate, Refused};
use crate::chat::Service;
use crate::rules::Zone;
use crate::store::{Claim, StartedBy, Store, WorkEnd};
use std::sync::{Mutex, OnceLock};

/// A claimed run that has been started and now needs its draft.
#[derive(Debug)]
pub struct Started {
    pub claim: Claim,
    pub title: String,
    pub classification: String,
}

type Runner = Box<dyn Fn(Vec<Started>) + Send + Sync>;

static RUNNER: OnceLock<Mutex<Option<Runner>>> = OnceLock::new();

fn runner() -> &'static Mutex<Option<Runner>> {
    RUNNER.get_or_init(|| Mutex::new(None))
}

/// Installs what makes the drafts. Without one, a pass keeps each next occurrence's reminder in place and
/// claims nothing, so a build or a test with no way to run a draft starts no task and loses no run.
pub fn set_runner(f: impl Fn(Vec<Started>) + Send + Sync + 'static) {
    *runner().lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
}

/// Whether a runner is installed.
pub fn can_run() -> bool {
    runner().lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Claims what is due and starts it, on an open store. Returns the runs started. Each is `working` when this
/// returns; its draft is made by [`execute`], on a thread of the runner's.
pub fn start_due(store: &mut Store, zone: &dyn Zone, now: i64, may_claim: bool) -> Vec<Started> {
    let Ok(claims) = store.assistant_schedule_pass(zone, now, may_claim) else { return Vec::new() };
    let mut started = Vec::new();
    for claim in claims {
        match assistant::begin(store, claim.item(), StartedBy::Schedule(&claim), now) {
            Ok((title, classification)) => started.push(Started { claim, title, classification }),
            // It could not start (the officer got there first, or closed it between the claim and now): the run
            // is over, and it is written down as such. Never tried again.
            Err(_) => {
                let _ = store.assistant_run_end(&claim, "not_started", now);
            }
        }
    }
    started
}

/// What one pass over the schedules does, called by `rules::pass`: claim and start what is due, then hand the
/// started runs to the runner.
pub fn tick(store: &mut Store, zone: &dyn Zone, now: i64) {
    let installed = can_run();
    let started = start_due(store, zone, now, installed);
    if started.is_empty() {
        return;
    }
    if let Some(run) = runner().lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        run(started);
    }
}

/// Makes the draft for a started run, through the gate, and ends the task and the run. A stop switch that is on,
/// or a spent day, ends the task `failed` with a plain note and makes no call. The task never stays `working`.
pub fn execute(store: &mut Store, gate: &Gate, service: &dyn Service, run: &Started, now: i64) {
    let item = run.claim.item();
    let called = gate.model_call(now, |_stopped| assistant::draft(service, &run.title, &run.classification));
    let drafted = match called {
        Ok(drafted) => drafted,
        Err(Refused::Stopped) => Err("stopped"),
        Err(Refused::Capped { .. }) => Err("capped"),
        Err(Refused::Store) => Err("store"),
    };
    let outcome = if drafted.is_ok() { "ready" } else { "failed" };
    assistant::settle(store, item, drafted, now);
    let _ = store.assistant_run_end(&run.claim, outcome, now);
}

/// Ends a started run without a draft: the app could not make one at all.
pub fn abandon(store: &mut Store, run: &Started, why: &'static str, now: i64) {
    assistant::finish(store, run.claim.item(), WorkEnd::Failed, None, Some(why), now);
    let _ = store.assistant_run_end(&run.claim, "failed", now);
}
