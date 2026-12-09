//! List runs (E-5, TD 6): one task, once per spreadsheet row, the officer approving each row.
//!
//! The guarantee is that no row is submitted twice, even across a crash. It rests on these:
//!  1. `committing` is written to `run_items` before the `approved` audit record, and the executor acts only
//!     after that record is written (see `approval::ItemObserver`). Only a row that is `awaiting_approval` can
//!     become `committing`, and only once: a second observer finds it `committing` and is refused.
//!  2. A row found `committing` when a run is picked up again is `unknown`, never retried by the shell. So is a
//!     row whose later step failed after an earlier step of the same row acted. So is a row whose executor sent
//!     an `approved` the officer never gave (#112): it may have acted anyway, however the run then ends. The
//!     refusal is also held in memory, and the run stops with an error if the mark cannot be saved (#130).
//!  3. A run will not continue while any row is `unknown` or `diverged`. Only the officer clears one, by saying
//!     what happened in the target app, and that is written to the audit trail.
//!  4. Every state change is a compare-and-set in the store, so a second caller cannot take a row the first holds.
//!  5. A run is held by one lease at a time (`Store::lease_run`). Picking a run up (`recover`), running it and
//!     the officer's answers all need the lease, so a crashed run is recovered only once its holder is gone and
//!     a live run's rows are never reset under it.
//!  6. A task has one unfinished list run at a time (#108). A start with that run's version and file picks it
//!     up; any other start is refused. Where a store already holds more than one, none starts or continues
//!     until the officer has ended all but one.
//!  7. A task with no step that asks for approval never starts or continues a list run (#113): its rows would
//!     act without ever reaching `committing`. So a row is `done` by a replay only from `committing`: one
//!     reported finished without an accepted approval is `unknown` (#130).
//!
//! No cell value is stored in `runs` or `run_items`: the run keeps the file's fingerprint, row count, whether
//! the first row is a header, and the column mapping (positions, never header text), and a resume must be given the same file again. A value
//! does reach the audit trail, in the `shown` text of an `approved` record (decision 0005), because the officer
//! approved that text. Nothing here logs or prints a value.

use crate::approval::{ItemObserver, RunContext};
use crate::csv::{self, InputSpec};
use crate::store::{AuditEntry, OpenRun, Store};
use crate::usage::{Event, Tally};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const PENDING: &str = "pending";
pub const RUNNING: &str = "running";
pub const AWAITING: &str = "awaiting_approval";
pub const COMMITTING: &str = "committing";
pub const DONE: &str = "done";
pub const DIVERGED: &str = "diverged";
pub const REJECTED: &str = "rejected";
pub const UNKNOWN: &str = "unknown";
/// The officer chose to leave a diverged row out. Not in TD 6's diagram: the officer's answer to a divergence.
pub const SKIPPED: &str = "skipped";

/// Where a run's rows came from, kept in `runs.inputs_source`. Column positions only, no header text and no values (#132).
pub fn source_json(file_sha256: &str, rows: usize, header: bool, mapping: &BTreeMap<String, usize>) -> String {
    json!({ "kind": "csv", "sha256": file_sha256, "rows": rows, "header": header, "map": mapping }).to_string()
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Every row is done, skipped or rejected.
    Finished,
    /// The run stopped at `item`, which is `diverged` or `unknown`.
    Stopped { item: i64, state: String },
    /// The run did not start: these rows are `unknown` or `diverged` and the officer must settle them first.
    Blocked { unknown: Vec<i64>, diverged: Vec<i64> },
    /// The officer ended the run, or asked it to stop between rows.
    Ended,
}

fn db<T>(r: crate::store::Result<T>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// How many of the task's steps the executor asks approval for whatever is on screen: its
/// `ReplayTask.Step.needsApproval` (ReplayTask.swift), option from row input included, without the commit-word
/// rules (target label and fixed option). So this can count fewer steps than the executor asks for, never more.
/// A step this cannot read makes the count 0.
pub fn approval_steps(task: &Value) -> usize {
    let Some(steps) = task["steps"].as_array() else { return 0 };
    let asks: Option<Vec<bool>> = steps.iter().map(step_asks).collect();
    asks.map_or(0, |a| a.into_iter().filter(|x| *x).count())
}

/// `None` for a step the executor would not load.
fn step_asks(step: &Value) -> Option<bool> {
    let role = match step["target"].as_object()?.get("role") {
        None => None,
        Some(r) => Some(r.as_str().filter(|r| !r.is_empty())?),
    };
    let flagged = match step["consequential"].as_str()? {
        "yes" | "unknown" => true,
        "no" => false,
        _ => return None,
    };
    let not_one_of = |roles: &[&str]| !role.is_some_and(|r| roles.contains(&r));
    let by_action = match step["action"].as_str()? {
        "press" => true,
        "set_value" => not_one_of(&["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"]),
        "select" => not_one_of(&["AXPopUpButton", "AXComboBox"]) || step["value"]["input"].is_string(),
        _ => return None,
    };
    Some(flagged || by_action)
}

/// Why a task version may not run over a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A step the executor would not load: it cannot be known which steps ask.
    Unreadable,
    /// Every step reads, but none is one the shell can be sure asks for approval.
    NoneSure,
}

impl Refusal {
    /// What the officer is told. The page shows this text and keeps no copy of its own.
    pub fn text(self) -> &'static str {
        match self {
            Refusal::Unreadable => {
                "this task cannot run over a list: a step in it cannot be read, so rows could run without your approval."
            }
            Refusal::NoneSure => {
                "this task cannot run over a list: it has no step the shell can be sure asks for approval. If a step \
                 should ask (for example one labelled Save or Submit), mark it consequential in review and save a new version."
            }
        }
    }
}

/// `None` when the task has a step that asks for approval and every step can be read.
pub fn refusal(task: &Value) -> Option<Refusal> {
    let unreadable = match task["steps"].as_array() {
        None => true,
        Some(steps) => steps.iter().any(|s| step_asks(s).is_none()),
    };
    if unreadable {
        Some(Refusal::Unreadable)
    } else if approval_steps(task) == 0 {
        Some(Refusal::NoneSure)
    } else {
        None
    }
}

/// Proof that a saved task version may run over a list. Only `require_approval_step` makes one.
#[derive(Debug)]
pub struct AsksApproval(());

/// Refuses a task version with no step that asks for approval. A saved version never changes, so the answer holds.
pub fn require_approval_step(store: &Store, task_id: &str, version: i64) -> Result<AsksApproval, String> {
    let body = db(store.task_body(task_id, version))?.ok_or("no such task version")?;
    let task: Value = serde_json::from_str(&body).map_err(|_| "the saved task is not readable")?;
    if let Some(why) = refusal(&task) {
        return Err(why.text().into());
    }
    // Here as well as in `run_replay_observed`, so a list run stops before any row is claimed.
    if !crate::approval::step_ids_ok(&task) {
        return Err("a step id in this task is not valid, so the run did not start".into());
    }
    Ok(AsksApproval(()))
}

/// `require_approval_step` for the task version a run was started with.
pub fn require_approval_step_of_run(store: &Store, run: &str) -> Result<AsksApproval, String> {
    let info = db(store.run_info(run))?.ok_or("no such run")?;
    require_approval_step(store, &info.0, info.1)
}

/// Makes a run safe to pick up again after a crash or a stop: a row that was `committing` becomes `unknown`
/// (the action may or may not have happened); a row that had only started or was waiting for the officer
/// becomes `pending` (it was not submitted; field-filling steps before its first card may have run). For a
/// run whose task asks for no approval (started before #113) that is not known: the row may already be in the
/// app, so the screen warns instead (`asks_approval`). Returns the rows made `unknown`.
///
/// Only the lease holder may call this: a row of a live run is not the caller's to reset.
fn recover(store: &mut Store, run: &str) -> Result<Vec<i64>, String> {
    let mut made_unknown = Vec::new();
    for (item, state, _) in db(store.run_items(run))? {
        match state.as_str() {
            COMMITTING => {
                if db(store.move_run_item(run, item, &[COMMITTING], UNKNOWN, None))? {
                    made_unknown.push(item);
                }
            }
            RUNNING | AWAITING => {
                db(store.move_run_item(run, item, &[RUNNING, AWAITING], PENDING, None))?;
            }
            _ => {}
        }
    }
    Ok(made_unknown)
}

/// Moves one row's state as the replay of that row goes. Held for one row.
struct Row<'a> {
    run: &'a str,
    item: i64,
    /// This observer moved the row to `committing`: the row is its own. A row already `committing` that this
    /// observer did not move belongs to someone else, or to a crashed run, and is refused.
    began: bool,
    /// The latest `commit_begins` was the one that moved the row (its first approval), not a later step's.
    fresh: bool,
    /// An `approved` the officer never gave was refused, whether or not the mark was saved.
    refused: bool,
}

impl<'a> Row<'a> {
    fn new(run: &'a str, item: i64) -> Self {
        Row { run, item, began: false, fresh: false, refused: false }
    }
}

impl ItemObserver for Row<'_> {
    fn approval_asked(&mut self, store: &mut Store) {
        // A later step's approval finds the row `committing` already: no change.
        let _ = store.move_run_item(self.run, self.item, &[RUNNING], AWAITING, None);
    }
    fn commit_begins(&mut self, store: &mut Store) -> bool {
        self.fresh = false;
        if self.began {
            // A later consequential step of the same row, after an earlier one acted. Still ours, still committing.
            return matches!(store.item_state(self.run, self.item), Ok(Some(s)) if s == COMMITTING);
        }
        // The one way in: awaiting_approval to committing, in one statement. Anything else is refused,
        // including a row that is already committing.
        let moved = store.move_run_item(self.run, self.item, &[AWAITING], COMMITTING, None).unwrap_or(false);
        self.began = moved;
        self.fresh = moved;
        moved
    }
    fn approval_refused(&mut self, store: &mut Store) {
        // Saved at once, so the row stays `unknown` however the run ends, a crash of the shell included.
        // No later approval is accepted for it either: an `unknown` row cannot begin to commit.
        self.refused = true;
        let _ = store.move_run_item(self.run, self.item, &[RUNNING, AWAITING, COMMITTING], UNKNOWN, None);
    }
    fn commit_aborted(&mut self, store: &mut Store) {
        // The record was refused, so the executor will not act on THIS approval. If it is the row's first
        // approval the row was not submitted and it goes back. If an earlier approved step may have acted, the
        // row stays `committing` and ends `unknown`: it must never look retryable.
        if self.fresh {
            let _ = store.move_run_item(self.run, self.item, &[COMMITTING], AWAITING, None);
            self.began = false;
            self.fresh = false;
        }
    }
}

/// Runs one row through `replay`. It is given the row's observer and returns the executor's report, or an
/// error when the executor ended or refused.
pub type ReplayRow<'a> = dyn FnMut(&mut Store, &RunContext, &Value, &mut dyn ItemObserver) -> Result<Value, String> + 'a;

pub struct RunParams<'a> {
    pub run: &'a str,
    pub task_ref: &'a str,
    pub officer: &'a str,
    /// One inputs object per row, in row order (`csv::build_rows`).
    pub rows: &'a [Value],
    /// Start at this row. Rows before it that are still pending stay pending.
    pub from: Option<i64>,
    /// Checked before each row. True ends the run between rows; a row already started is finished or stopped first.
    pub stop: &'a dyn Fn() -> bool,
    /// Where finished rows are counted (#35).
    pub usage: &'a Tally,
}

/// Runs the pending rows in order. Stops at the first `diverged` or `unknown` row.
pub fn run_rows(store: &mut Store, p: &RunParams, replay: &mut ReplayRow) -> Result<Outcome, String> {
    // The lease first: nothing below may touch a row while another holder has this run.
    let _lease = db(store.lease_run(p.run))?.ok_or("this run is already going, here or in another window")?;
    let info = db(store.run_info(p.run))?.ok_or("no such run")?;
    if info.3 == "ended" {
        return Err("the officer ended this run".into());
    }
    if db(store.run_items(p.run))?.len() != p.rows.len() {
        return Err("the file no longer matches the run".into());
    }
    // Here as well as in the commands: every row runs through this function.
    require_approval_step(store, &info.0, info.1)?;
    // Before any row is touched: another unfinished run of this task may already have created these rows.
    let others = db(store.mark_list_run_running(p.run, &info.0))?;
    if !others.is_empty() {
        let mut all = with_gate(store, &info.0, others);
        // This run passed `require_approval_step` above.
        all.push((OpenRun { id: p.run.into(), version: info.1, inputs_source: info.2 }, true));
        return Err(several_unfinished(&all));
    }
    recover(store, p.run)?;

    // Retry: a diverged or rejected row the officer chose to start from is asked again, on the record.
    if let Some(from) = p.from {
        if matches!(db(store.item_state(p.run, from))?.as_deref(), Some(DIVERGED) | Some(REJECTED)) {
            answer_locked(store, p.run, from, Answer::Retry, p.officer, now_secs())?;
        }
    }
    let items = db(store.run_items(p.run))?;
    let pick = |want: &str| items.iter().filter(|(_, s, _)| s == want).map(|(i, _, _)| *i).collect::<Vec<_>>();
    let (unknown, diverged) = (pick(UNKNOWN), pick(DIVERGED));
    if !unknown.is_empty() || !diverged.is_empty() {
        let _ = store.finish_run(p.run, "stopped");
        return Ok(Outcome::Blocked { unknown, diverged });
    }

    let start = p.from.unwrap_or(1);
    for (item, _, _) in items.iter().filter(|(i, s, _)| *i >= start && s == PENDING) {
        let item = *item;
        if (p.stop)() {
            let _ = store.finish_run(p.run, "stopped");
            return Ok(Outcome::Ended);
        }
        // The claim. If another caller holds the row, this one does not touch it.
        if !db(store.move_run_item(p.run, item, &[PENDING], RUNNING, None))? {
            continue;
        }
        let ctx = RunContext { officer: p.officer.into(), task_ref: p.task_ref.into(), run: p.run.into(), item: Some(item) };
        let inputs = &p.rows[(item - 1) as usize];
        let mut row = Row::new(p.run, item);
        let result = replay(store, &ctx, inputs, &mut row);
        // A refusal decides the row whatever the executor reports.
        let settled = if row.refused {
            mark_refused(store, p.run, item)?
        } else {
            settle(store, p.run, item, &result)?
        };
        match settled {
            Settled::Done => p.usage.note(Event::RowDone),
            Settled::Next => {}
            Settled::Halt(state) => {
                let _ = store.finish_run(p.run, "stopped");
                return Ok(Outcome::Stopped { item, state });
            }
            Settled::Paused => {
                let _ = store.finish_run(p.run, "stopped");
                return Ok(Outcome::Ended);
            }
        }
    }
    let items = db(store.run_items(p.run))?;
    let open = items.iter().any(|(_, s, _)| s == PENDING);
    let _ = store.finish_run(p.run, if open { "stopped" } else { "finished" });
    Ok(if open { Outcome::Ended } else { Outcome::Finished })
}

enum Settled {
    /// The replay finished the row. The run goes on.
    Done,
    /// The row ended without being done. The run goes on.
    Next,
    /// The row ended `unknown` or `diverged`: the run stops here until the officer answers.
    Halt(String),
    /// The officer stopped the row before it was submitted: it is `pending` again and the run stops.
    Paused,
}

/// Makes sure a row with a refused approval is saved as `unknown`. If it cannot be, the run ends in an error.
fn mark_refused(store: &mut Store, run: &str, item: i64) -> Result<Settled, String> {
    let moved = store.move_run_item(run, item, &[PENDING, RUNNING, AWAITING, COMMITTING], UNKNOWN, None);
    let saved = matches!(moved, Ok(true)) || matches!(store.item_state(run, item), Ok(Some(s)) if s == UNKNOWN);
    if !saved {
        let _ = store.finish_run(run, "stopped");
        return Err(format!(
            "row {item} may have been acted on without approval and could not be marked unknown; check the app \
             before running again"
        ));
    }
    Ok(Settled::Halt(UNKNOWN.into()))
}

/// Writes the row's end state from what the replay reported.
///
/// The rule that prevents a second submit: a row that reached `committing` is `done` only when the executor
/// says the run finished. Every other end, including an executor that died, is `unknown`. A row that did not
/// reach `committing` is never `done` here (#130).
fn settle(store: &mut Store, run: &str, item: i64, result: &Result<Value, String>) -> Result<Settled, String> {
    let outcome = result.as_ref().ok().and_then(|r| r["outcome"].as_str());
    let committed = |store: &Store| db(store.item_state(run, item)).map(|s| s.as_deref() == Some(COMMITTING));
    // Already `unknown`: nothing the executor reports changes that.
    if db(store.item_state(run, item))?.as_deref() == Some(UNKNOWN) {
        return Ok(Settled::Halt(UNKNOWN.into()));
    }
    match outcome {
        Some("finished") => {
            if db(store.move_run_item(run, item, &[COMMITTING], DONE, None))? {
                return Ok(Settled::Done);
            }
            // Finished without an accepted approval, or in a state the shell did not expect: not done.
            db(store.move_run_item(run, item, &[RUNNING, AWAITING, PENDING], UNKNOWN, None))?;
            Ok(Settled::Halt(UNKNOWN.into()))
        }
        Some("not_approved") => {
            if committed(store)? {
                db(store.move_run_item(run, item, &[COMMITTING], UNKNOWN, None))?;
                return Ok(Settled::Halt(UNKNOWN.into()));
            }
            // The officer said no at the row's first card: it was not submitted, though field-filling steps
            // before that card may have run. The run goes on to the next.
            db(store.move_run_item(run, item, &[AWAITING, RUNNING], REJECTED, None))?;
            Ok(Settled::Next)
        }
        // The officer pressed Stop before the commit: the row was not submitted (field-filling steps before its
        // first card may have run), so it goes back to be run again.
        Some("stopped") if !committed(store)? => {
            db(store.move_run_item(run, item, &[RUNNING, AWAITING], PENDING, None))?;
            Ok(Settled::Paused)
        }
        // Diverged, stopped after the commit, refused, the executor ended, an unreadable reply: nothing
        // proves what happened.
        _ => {
            if committed(store)? {
                db(store.move_run_item(run, item, &[COMMITTING], UNKNOWN, None))?;
                return Ok(Settled::Halt(UNKNOWN.into()));
            }
            let step = result.as_ref().ok().and_then(|r| r["step"].as_str()).map(String::from);
            db(store.move_run_item(run, item, &[RUNNING, AWAITING], DIVERGED, step.as_deref()))?;
            Ok(Settled::Halt(DIVERGED.into()))
        }
    }
}

// MARK: the officer's answers

/// What the officer may do with a row that stopped the run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    /// `unknown`: they checked the app and the row was created. It will not be run again.
    MarkDone,
    /// `unknown`: they checked and it was not created. It goes back to `pending`.
    MarkNotDone,
    /// `diverged`: leave this row out.
    Skip,
    /// `diverged`: they did this row by hand.
    FixedByHand,
    /// `diverged` or `rejected`: the row was not submitted (field-filling steps before its first card may
    /// have run); ask for it again.
    Retry,
}

impl Answer {
    fn allowed(self) -> (&'static [&'static str], &'static str, &'static str) {
        match self {
            Answer::MarkDone => (&[UNKNOWN], DONE, "marked done after checking the app"),
            Answer::MarkNotDone => (&[UNKNOWN], PENDING, "marked not done after checking the app"),
            Answer::Skip => (&[DIVERGED], SKIPPED, "skipped"),
            Answer::FixedByHand => (&[DIVERGED], DONE, "done by hand"),
            Answer::Retry => (&[DIVERGED, REJECTED], PENDING, "asked again"),
        }
    }
}

/// Records the officer's answer for a row, then applies it. The trail is written first: if it cannot be, the
/// row is left as it was. The record names the row and the answer, never a value.
pub fn officer_answer(store: &mut Store, run: &str, item: i64, answer: Answer, officer: &str, now: i64) -> Result<(), String> {
    let _lease = db(store.lease_run(run))?.ok_or("the run is going; stop it before answering")?;
    answer_locked(store, run, item, answer, officer, now)
}

/// `officer_answer` for a caller that already holds the run's lease.
fn answer_locked(store: &mut Store, run: &str, item: i64, answer: Answer, officer: &str, now: i64) -> Result<(), String> {
    if !crate::approval::valid_officer(officer) {
        return Err("the officer's name is needed".into());
    }
    let (from, to, words) = answer.allowed();
    let info = db(store.run_info(run))?.ok_or("no such run")?;
    let state = db(store.item_state(run, item))?.ok_or("no such row")?;
    if !from.contains(&state.as_str()) {
        return Err(format!("row {item} is {state}; this answer is for a row that is {}", from.join(" or ")));
    }
    let task_ref = format!("{}@{}", info.0, info.1);
    let shown = format!("Row {item} {words}");
    db(store.append_event(&AuditEntry {
        at: now,
        officer,
        event: "item_marked_by_officer",
        task: Some(&task_ref),
        run: Some(run),
        item: Some(item),
        step: None,
        shown: Some(&shown),
    }))?;
    if !db(store.move_run_item(run, item, from, to, None))? {
        return Err(format!("row {item} changed while this was being recorded; look at the run again"));
    }
    Ok(())
}

/// Ends the run. Rows still pending stay pending; nothing more will run. Recorded as `run_finished`.
pub fn end_run(store: &mut Store, run: &str, officer: &str, now: i64) -> Result<(), String> {
    let _lease = db(store.lease_run(run))?.ok_or("the run is going; stop it before ending it")?;
    if !crate::approval::valid_officer(officer) {
        return Err("the officer's name is needed".into());
    }
    let info = db(store.run_info(run))?.ok_or("no such run")?;
    let task_ref = format!("{}@{}", info.0, info.1);
    db(store.append_event(&AuditEntry {
        at: now,
        officer,
        event: "run_finished",
        task: Some(&task_ref),
        run: Some(run),
        item: None,
        step: None,
        shown: Some("ended by the officer"),
    }))?;
    db(store.finish_run(run, "ended"))
}

/// Whether this saved task version passes `require_approval_step`.
fn asks_approval(store: &Store, task_id: &str, version: i64) -> bool {
    require_approval_step(store, task_id, version).is_ok()
}

/// Each open run with whether its task version asks for approval, so whether it can be resumed.
fn with_gate(store: &Store, task_id: &str, runs: Vec<OpenRun>) -> Vec<(OpenRun, bool)> {
    runs.into_iter().map(|r| { let ok = asks_approval(store, task_id, r.version); (r, ok) }).collect()
}

/// A run's rows for the screen: row number and state. No values.
pub fn status(store: &Store, run: &str) -> Result<Value, String> {
    let info = db(store.run_info(run))?.ok_or("no such run")?;
    let items: Vec<Value> = db(store.run_items(run))?
        .into_iter()
        .map(|(i, s, step)| json!({ "item": i, "state": s, "last_step": step }))
        .collect();
    // False: the shell refuses to continue this run, and its waiting rows may already be in the app.
    Ok(json!({ "run": run, "status": info.3, "items": items, "asks_approval": asks_approval(store, &info.0, info.1) }))
}

/// What a run remembers about its file.
#[derive(Debug, PartialEq)]
pub struct Source {
    pub sha256: String,
    /// The officer said the first row holds column names.
    pub header: bool,
    /// Input name to column position, from 1. Never a column's text (#132).
    pub map: BTreeMap<String, usize>,
    /// Saved before positions: the map holds column text, so the run cannot be rebuilt.
    pub names_kept: bool,
}

fn parse_source(source: &str) -> Option<Source> {
    let v: Value = serde_json::from_str(source).ok()?;
    if v["kind"] != "csv" {
        return None;
    }
    Some(Source {
        sha256: v["sha256"].as_str()?.to_string(),
        header: v["header"].as_bool().unwrap_or(true),
        map: v["map"]
            .as_object()
            .map(|m| m.iter().filter_map(|(k, c)| c.as_u64().map(|c| (k.clone(), c as usize))).collect())
            .unwrap_or_default(),
        names_kept: v["map"].as_object().is_some_and(|m| m.values().any(|c| !c.is_u64())),
    })
}

/// The run's recorded source, checked against the file the officer gave again. A different file is refused,
/// because the row numbers would no longer mean the same people.
pub fn check_same_file(source: &str, file_sha256: &str) -> Result<Source, String> {
    let src = parse_source(source).ok_or("this run was not started from a file")?;
    if src.sha256 != file_sha256 {
        return Err("this is not the file the run started with, so it cannot continue".into());
    }
    if src.names_kept {
        return Err("this run was saved by an older version that kept column names, so it cannot continue. End it and start again.".into());
    }
    Ok(src)
}

/// What the command layer needs to run: the run, one inputs object per row, and whether it was picked up.
#[derive(Debug)]
pub struct Loaded {
    pub run: String,
    pub rows: Vec<Value>,
    pub resumed: bool,
}

/// The rows of an existing run, built from the file the officer gives again. The bytes that are hashed are the
/// bytes that are parsed.
pub fn rows_for_run(store: &Store, run: &str, path: &std::path::Path, inputs: &[InputSpec]) -> Result<Vec<Value>, String> {
    let info = db(store.run_info(run))?.ok_or("no such run")?;
    let bytes = csv::read_bytes(path)?;
    let src = check_same_file(&info.2, &csv::fingerprint(&bytes))?;
    let file = csv::parse(&bytes, src.header)?;
    let rows = csv::build_rows(&file, &src.map, inputs)?;
    if db(store.run_items(run))?.len() != rows.len() {
        return Err("the file no longer matches the run".into());
    }
    Ok(rows)
}

fn named(runs: &[&OpenRun]) -> String {
    runs.iter().map(|r| format!("{} (version {})", r.id, r.version)).collect::<Vec<_>>().join(", ")
}

/// Why nothing starts or continues while a task has more than one unfinished run. Run ids and versions only.
/// The flag is whether the run's task version asks for approval: a run that does not cannot be resumed, so it
/// is not one the officer may keep.
fn several_unfinished(runs: &[(OpenRun, bool)]) -> String {
    let all: Vec<&OpenRun> = runs.iter().map(|(r, _)| r).collect();
    let refused: Vec<&OpenRun> = runs.iter().filter(|(_, ok)| !ok).map(|(r, _)| r).collect();
    let head = format!("this task has {} unfinished list runs: {}.", runs.len(), named(&all));
    if refused.len() == runs.len() {
        return format!(
            "{head} None of them can be resumed, because their task versions have no approval step the shell can be \
             sure of. Check the app for rows they may already have entered, then end them all."
        );
    }
    let keep = if refused.is_empty() {
        "end all but one".to_string()
    } else {
        format!(
            "end {} (it cannot be resumed: its task version has no approval step) and all but one of the others",
            named(&refused)
        )
    };
    format!(
        "{head} None of them will start or continue, because a row created in one may still be waiting in another. \
         Check the target app, then {keep}. Before you continue that one, check that none of its waiting rows is \
         already in the app; if any is, end it too."
    )
}

/// The one unfinished run this start may pick up: the task's only one, with the same version and file.
fn resumable(open: &[(OpenRun, bool)], version: i64, file_sha256: &str) -> Result<String, String> {
    let [(run, asks)] = open else { return Err(several_unfinished(open)) };
    if !asks {
        return Err(format!(
            "this task has an unfinished list run: {}. It cannot be resumed because its task has no approval step \
             the shell can be sure of. Check the app for rows it may already have entered, then end it.",
            named(&[run])
        ));
    }
    if run.version == version && parse_source(&run.inputs_source).is_some_and(|s| s.sha256 == file_sha256) {
        return Ok(run.id.clone());
    }
    Err(format!(
        "this task has an unfinished list run: {}. Resume it with the version and file it started with (a copy \
         saved again counts as a different file), or end it, before starting another.",
        named(&[run])
    ))
}

/// Starts a run over the file if the task has no unfinished list run. If it has exactly one, over this same
/// version and file, that run is picked up, with the mapping it started with, and nothing new is created:
/// rows already done are never asked again, and a row that was `committing` shows as `unknown` for the
/// officer. `read_sha` is the fingerprint the preview gave; a file that differs now is refused. Every other start is refused and writes nothing (#108), and so is any start of a task with no step
/// that asks for approval (#113).
#[allow(clippy::too_many_arguments)]
pub fn start_or_resume(
    store: &mut Store,
    path: &std::path::Path,
    task_id: &str,
    version: i64,
    inputs: &[InputSpec],
    header: bool,
    mapping: &BTreeMap<String, usize>,
    read_sha: &str,
    new_run: &str,
    now: i64,
) -> Result<Loaded, String> {
    require_approval_step(store, task_id, version)?;
    let bytes = csv::read_bytes(path)?;
    let sha = csv::fingerprint(&bytes);
    // Positions mean what the officer saw only in the file they read; a changed file would put them on other columns.
    if sha != read_sha {
        return Err("the file changed since you read it; read it again".into());
    }
    let mut open = db(store.open_list_runs_of(task_id))?;
    if open.is_empty() {
        let file = csv::parse(&bytes, header)?;
        let rows = csv::build_rows(&file, mapping, inputs)?;
        let source = source_json(&sha, rows.len(), header, mapping);
        // Checked again inside the insert's transaction: another shell may have started one meanwhile.
        open = db(store.start_list_run(new_run, task_id, version, &source, rows.len() as i64, now))?;
        if open.is_empty() {
            return Ok(Loaded { run: new_run.to_string(), rows, resumed: false });
        }
    }
    let run = resumable(&with_gate(store, task_id, open), version, &sha)?;
    let rows = rows_for_run(store, &run, path, inputs)?;
    Ok(Loaded { run, rows, resumed: true })
}

/// Unfinished list runs for the screen: which, for what task, and how far. No values.
pub fn unfinished(store: &Store) -> Result<Value, String> {
    let mut out = Vec::new();
    for (id, task, version, status, _) in db(store.open_list_runs())? {
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        for (_, s, _) in db(store.run_items(&id))? {
            *counts.entry(s).or_default() += 1;
        }
        out.push(json!({
            "run": id, "task": task, "version": version, "status": status, "counts": counts,
            "asks_approval": asks_approval(store, &task, version),
        }));
    }
    Ok(Value::Array(out))
}

/// After a crash or a restart, a run nobody holds still shows rows as they were when it died. With the lease
/// (no one else has the run) they are recovered, so the screen shows `unknown` rows where the officer must
/// answer. Does nothing for a run that is going.
pub fn settle_orphans(store: &mut Store, run: &str) -> Result<(), String> {
    if let Some(_lease) = db(store.lease_run(run))? {
        recover(store, run)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Fixed;

    static NO_LOG: Tally = Tally::off();

    /// A task body with one step that asks for approval.
    const GATED: &str = r#"{"steps":[{"id":"s1","action":"press","target":{"role":"AXButton"},"consequential":"yes"}]}"#;
    /// Every step is one the executor runs without asking.
    const UNGATED: &str = r#"{"steps":[{"id":"s1","action":"set_value","target":{"role":"AXTextField"},"consequential":"no"}]}"#;

    fn step(action: &str, role: &str, consequential: &str) -> Value {
        json!({"action": action, "target": {"role": role}, "consequential": consequential})
    }

    #[test]
    fn a_step_asks_for_approval_by_the_executors_rule() {
        let count = |s: Value| approval_steps(&json!({ "steps": [s] }));
        for flag in ["yes", "unknown"] {
            assert_eq!(count(step("set_value", "AXTextField", flag)), 1, "{flag}");
        }
        assert_eq!(count(step("press", "AXButton", "no")), 1, "a press always asks");
        for role in ["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"] {
            assert_eq!(count(step("set_value", role, "no")), 0, "{role}");
        }
        let pick = |role: &str, value: Value| {
            let mut s = step("select", role, "no");
            s["value"] = value;
            count(s)
        };
        for role in ["AXPopUpButton", "AXComboBox"] {
            assert_eq!(pick(role, json!({"input": "x"})), 1, "{role}: an option from the row asks");
            assert_eq!(pick(role, json!({"constant": "Teacher", "confirmed_no_personal_data": true})), 0, "{role}");
        }
        assert_eq!(count(step("select", "AXMenuButton", "no")), 1, "a menu button's items are commands");
        assert_eq!(count(step("set_value", "AXPopUpButton", "no")), 1);
        assert_eq!(count(step("select", "AXTextField", "no")), 1);
        assert_eq!(count(json!({"action":"set_value","target":{"label":"Name"},"consequential":"no"})), 1, "no role");
    }

    /// The cases both sides read: `schema/fixtures/needs-approval-cases.json`. The executor's own rule
    /// (`ReplayTask.Step.needsApproval`) is checked against the same file in ReplayTests.swift.
    fn needs_approval_cases() -> Vec<Value> {
        let doc: Value = serde_json::from_str(include_str!("../../../schema/fixtures/needs-approval-cases.json")).unwrap();
        doc["cases"].as_array().unwrap().clone()
    }

    #[test]
    fn the_shells_rule_matches_the_shared_case_table() {
        let cases = needs_approval_cases();
        assert!(cases.len() > 100, "the table was emptied");
        for c in &cases {
            let shell = c["shell_asks"].as_bool().unwrap();
            assert_eq!(step_asks(&c["step"]), Some(shell), "{}", c["name"]);
            // The shell never counts a step the executor would not gate.
            assert!(!shell || c["executor_asks"].as_bool().unwrap(), "{}", c["name"]);
        }
        // The two rules differ only where the executor reads a commit word.
        let differ: Vec<_> = cases.iter().filter(|c| c["shell_asks"] != c["executor_asks"]).collect();
        assert!(!differ.is_empty() && differ.iter().all(|c| c["executor_asks"] == true), "{differ:?}");
    }

    #[test]
    fn each_refusal_has_its_own_true_wording() {
        let unreadable = json!({ "steps": [step("press", "AXButton", "yes"), json!({"action": "press"})] });
        assert_eq!(refusal(&unreadable), Some(Refusal::Unreadable));
        for task in [json!({}), json!(null), json!({"steps": "s1"})] {
            assert_eq!(refusal(&task), Some(Refusal::Unreadable), "{task}");
        }
        let none_sure = json!({ "steps": [step("set_value", "AXTextField", "no")] });
        assert_eq!(refusal(&none_sure), Some(Refusal::NoneSure));
        assert_eq!(refusal(&json!({"steps": []})), Some(Refusal::NoneSure));
        assert_eq!(refusal(&json!({ "steps": [step("press", "AXButton", "no")] })), None);
        // The wording does not claim a count of commit words it does not know, and says what to do.
        let t = Refusal::NoneSure.text();
        assert!(t.contains("no step the shell can be sure asks for approval") && t.contains("mark it consequential"), "{t}");
        assert!(!t.contains("cannot be read"), "{t}");
        let t = Refusal::Unreadable.text();
        assert!(t.contains("cannot be read") && !t.contains("no step"), "{t}");
        // And the refusal a start gives is that text.
        let (mut s, _) = store_with_path();
        s.save_task("tsk_n", "No card", UNGATED, 2).unwrap();
        assert_eq!(require_approval_step(&s, "tsk_n", 1).unwrap_err(), Refusal::NoneSure.text());
        s.save_task("tsk_u", "Unreadable", r#"{"steps":[{"action":"press"}]}"#, 3).unwrap();
        assert_eq!(require_approval_step(&s, "tsk_u", 1).unwrap_err(), Refusal::Unreadable.text());
    }

    fn open(id: &str, version: i64) -> OpenRun {
        OpenRun { id: id.into(), version, inputs_source: format!(r#"{{"kind":"csv","sha256":"{id}-sha"}}"#) }
    }

    #[test]
    fn one_refused_run_is_not_advised_a_resume() {
        let why = resumable(&[(open("run_a", 1), false)], 1, "run_a-sha").unwrap_err();
        assert!(why.contains("run_a") && why.contains("cannot be resumed") && why.contains("then end it"), "{why}");
        assert!(!why.contains("Resume it with"), "{why}");
        // Control: the same run that asks for approval, with its own version and file, is picked up.
        assert_eq!(resumable(&[(open("run_a", 1), true)], 1, "run_a-sha").unwrap(), "run_a");
        // A refused run is not picked up even with the version and file it started with.
        assert!(resumable(&[(open("run_a", 1), false)], 1, "run_a-sha").is_err());
    }

    #[test]
    fn two_refused_runs_are_told_to_end_them_all() {
        let why = resumable(&[(open("run_a", 1), false), (open("run_b", 2), false)], 1, "x").unwrap_err();
        assert!(why.contains("run_a") && why.contains("run_b"), "{why}");
        assert!(why.contains("None of them can be resumed") && why.contains("end them all"), "{why}");
        assert!(!why.contains("all but one"), "{why}");
    }

    #[test]
    fn a_mix_counts_only_the_resumable_runs_toward_all_but_one() {
        let mix = [(open("run_a", 1), false), (open("run_b", 1), true), (open("run_c", 1), true)];
        let why = several_unfinished(&mix);
        assert!(why.contains("end run_a (version 1) (it cannot be resumed") && why.contains("all but one of the others"), "{why}");
        assert!(!why.contains("end them all"), "{why}");
        // One refused and one resumable: end the refused one, keep the other.
        let why = resumable(&[(open("run_a", 1), false), (open("run_b", 1), true)], 1, "run_b-sha").unwrap_err();
        assert!(why.contains("end run_a") && why.contains("all but one of the others"), "{why}");
        // All resumable: the old advice.
        let why = several_unfinished(&[(open("run_b", 1), true), (open("run_c", 1), true)]);
        assert!(why.contains("then end all but one."), "{why}");
        assert!(!why.contains("cannot be resumed"), "{why}");
    }

    #[test]
    fn the_run_screens_data_says_whether_a_run_asks_for_approval() {
        let mut s = store();
        s.save_task("tsk_n", "No card", UNGATED, 2).unwrap();
        s.start_run("run_old", "tsk_n", 1, "{}", 3).unwrap();
        s.create_run_items("run_old", 1).unwrap();
        assert_eq!(status(&s, "run_1").unwrap()["asks_approval"], true);
        assert_eq!(status(&s, "run_old").unwrap()["asks_approval"], false);
        let listed = unfinished(&s).unwrap();
        let flag = |run: &str| listed.as_array().unwrap().iter().find(|r| r["run"] == run).map(|r| r["asks_approval"].clone());
        assert_eq!(flag("run_old"), Some(json!(false)));
        assert_eq!(flag("run_1"), Some(json!(true)));
    }

    #[test]
    fn a_task_with_a_step_that_cannot_be_read_counts_nothing() {
        let good = step("press", "AXButton", "yes");
        for bad in [
            json!(null),
            json!({}),
            json!({"action":"press","target":{"role":"AXButton"}}),
            json!({"action":"press","target":{"role":"AXButton"},"consequential":true}),
            step("press", "AXButton", "maybe"),
            step("type_keys", "AXTextField", "yes"),
            step("press", "", "yes"),
            json!({"action":"press","target":{"role":7},"consequential":"yes"}),
            json!({"action":"press","consequential":"yes"}),
        ] {
            assert_eq!(approval_steps(&json!({ "steps": [good, bad] })), 0, "{bad}");
        }
        for task in [json!({}), json!({"steps": []}), json!({"steps": "s1"}), json!(null)] {
            assert_eq!(approval_steps(&task), 0, "{task}");
        }
    }

    #[test]
    fn a_task_with_no_approval_step_gets_no_run() {
        let (mut s, dir) = store_with_path();
        let dir = dir.parent().unwrap().to_path_buf();
        for (task, body) in [("tsk_n", UNGATED), ("tsk_bad", "not json")] {
            s.save_task(task, "No card", body, 2).unwrap();
            assert!(require_approval_step(&s, task, 1).is_err());
            let path = dir.join("rows.csv");
            std::fs::write(&path, "name\nTest Person\n").unwrap();
            let why = start_or_resume(&mut s, &path, task, 1, &[], true, &BTreeMap::new(), &csv::fingerprint(&std::fs::read(&path).unwrap()), "run_n", 3).unwrap_err();
            assert!(why.contains(if task == "tsk_n" { "no step the shell can be sure asks" } else { "not readable" }), "{why}");
            assert_nothing_written(&s, "run_n");
        }
        assert!(require_approval_step(&s, "tsk_x", 1).is_ok());
    }

    #[test]
    fn a_run_made_before_the_rule_neither_resumes_nor_runs() {
        let mut s = store();
        s.save_task("tsk_n", "No card", UNGATED, 2).unwrap();
        // As the old code left it: an unfinished run of such a task, one row mid-way.
        s.start_run("run_old", "tsk_n", 1, "{}", 3).unwrap();
        s.create_run_items("run_old", 2).unwrap();
        s.move_run_item("run_old", 1, &[PENDING], RUNNING, None).unwrap();
        let before = (s.run_info("run_old").unwrap(), s.run_items("run_old").unwrap());
        assert!(require_approval_step_of_run(&s, "run_old").unwrap_err().contains("no step the shell can be sure asks"));
        let rows = vec![json!({}); 2];
        let never = || false;
        let mut p = params(&rows, &never);
        p.run = "run_old";
        let why = run_rows(&mut s, &p, &mut |_, _, _, _| panic!("the executor must not start")).unwrap_err();
        assert!(why.contains("no step the shell can be sure asks"), "{why}");
        assert_eq!((s.run_info("run_old").unwrap(), s.run_items("run_old").unwrap()), before);
        // The officer can still end it.
        end_run(&mut s, "run_old", "Test Officer", 4).unwrap();
        assert!(require_approval_step_of_run(&s, "run_1").is_ok());
    }

    /// A replay of a row that is approved, recorded and finished.
    fn finishes_approved(st: &mut Store, _: &RunContext, _: &Value, obs: &mut dyn ItemObserver) -> Result<Value, String> {
        obs.approval_asked(st);
        assert!(obs.commit_begins(st));
        Ok(json!({"outcome":"finished"}))
    }

    fn store() -> Store {
        store_with_path().0
    }

    fn store_with_path() -> (Store, std::path::PathBuf) {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        // The clock alone repeats between parallel tests (#100).
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("companion-listrun-{}-{n}-{k}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Store::open(&dir.join("s.db"), &Fixed([9u8; 32])).unwrap();
        s.save_task("tsk_x", "Test task", GATED, 1).unwrap();
        s.start_run("run_1", "tsk_x", 1, "{}", 1).unwrap();
        s.create_run_items("run_1", 3).unwrap();
        (s, dir.join("s.db"))
    }

    fn states(s: &Store) -> Vec<String> {
        s.run_items("run_1").unwrap().into_iter().map(|r| r.1).collect()
    }

    fn params<'a>(rows: &'a [Value], stop: &'a dyn Fn() -> bool) -> RunParams<'a> {
        RunParams { run: "run_1", task_ref: "tsk_x@1", officer: "Test Officer", rows, from: None, stop, usage: &NO_LOG }
    }

    #[test]
    fn a_crash_while_committing_leaves_the_row_unknown_and_blocks_the_run() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let mut seen = 0;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, ctx, _, obs| {
            seen += 1;
            assert_eq!(ctx.item, Some(seen));
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            if seen == 2 {
                return Err("the executor ended before the run finished".into());
            }
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 2, state: UNKNOWN.into() });
        assert_eq!(states(&s), ["done", "unknown", "pending"]);

        // Resume: nothing runs while a row is unknown.
        let mut ran = false;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| {
            ran = true;
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Blocked { unknown: vec![2], diverged: vec![] });
        assert!(!ran);
    }

    #[test]
    fn a_run_picked_up_after_the_shell_died_treats_committing_as_unknown_and_waiting_rows_as_pending() {
        let s = &mut store();
        s.move_run_item("run_1", 1, &[PENDING], COMMITTING, None).unwrap();
        s.move_run_item("run_1", 2, &[PENDING], AWAITING, None).unwrap();
        assert_eq!(recover(s, "run_1").unwrap(), vec![1]);
        assert_eq!(states(s), ["unknown", "pending", "pending"]);
    }

    #[test]
    fn the_officer_marks_unknown_rows_and_every_answer_is_audited() {
        let mut s = store();
        s.move_run_item("run_1", 1, &[PENDING], UNKNOWN, None).unwrap();
        s.move_run_item("run_1", 2, &[PENDING], UNKNOWN, None).unwrap();
        // Wrong answer for the state is refused and writes nothing.
        assert!(officer_answer(&mut s, "run_1", 3, Answer::MarkDone, "Test Officer", 5).is_err());
        assert!(officer_answer(&mut s, "run_1", 1, Answer::Skip, "Test Officer", 5).is_err());
        assert!(officer_answer(&mut s, "run_1", 1, Answer::MarkDone, "", 5).is_err());
        assert_eq!(s.audit_count().unwrap(), 0);
        officer_answer(&mut s, "run_1", 1, Answer::MarkDone, "Test Officer", 5).unwrap();
        officer_answer(&mut s, "run_1", 2, Answer::MarkNotDone, "Test Officer", 6).unwrap();
        assert_eq!(states(&s), ["done", "pending", "pending"]);
        assert_eq!(s.audit_count().unwrap(), 2);
        s.verify_audit().unwrap();
        // The same row cannot be answered twice.
        assert!(officer_answer(&mut s, "run_1", 1, Answer::MarkDone, "Test Officer", 7).is_err());
    }

    #[test]
    fn a_divergence_stops_the_run_and_the_officer_can_skip_fix_by_hand_or_retry() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| {
            Ok(json!({"outcome":"diverged","step":"s2","reason":"x"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 1, state: DIVERGED.into() });
        assert_eq!(states(&s), ["diverged", "pending", "pending"]);
        assert_eq!(s.run_items("run_1").unwrap()[0].2.as_deref(), Some("s2"));

        // Not answered: blocked.
        let out = run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| panic!("must not run")).unwrap();
        assert_eq!(out, Outcome::Blocked { unknown: vec![], diverged: vec![1] });

        officer_answer(&mut s, "run_1", 1, Answer::Skip, "Test Officer", 1).unwrap();
        // Resume from row 3: row 2 stays pending and is not run.
        let mut ran = vec![];
        let mut p = params(&rows, &never);
        p.from = Some(3);
        let out = run_rows(&mut s, &p, &mut |st, ctx, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            ran.push(ctx.item.unwrap());
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(ran, vec![3]);
        assert_eq!(out, Outcome::Ended);
        assert_eq!(states(&s), ["skipped", "pending", "done"]);
    }

    #[test]
    fn retrying_a_diverged_row_asks_again_from_that_row() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| Ok(json!({"outcome":"diverged"}))).unwrap();
        let mut p = params(&rows, &never);
        p.from = Some(1);
        let out = run_rows(&mut s, &p, &mut finishes_approved).unwrap();
        assert_eq!(out, Outcome::Finished);
        assert_eq!(states(&s), ["done", "done", "done"]);
    }

    #[test]
    fn a_rejected_row_is_not_run_and_the_run_goes_on() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, ctx, _, obs| {
            obs.approval_asked(st);
            if ctx.item == Some(2) {
                return Ok(json!({"outcome":"not_approved","step":"s9"}));
            }
            assert!(obs.commit_begins(st));
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Finished);
        assert_eq!(states(&s), ["done", "rejected", "done"]);
    }

    #[test]
    fn divergence_after_the_commit_began_is_unknown_not_diverged() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            obs.commit_begins(st);
            Ok(json!({"outcome":"diverged","step":"s9"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 1, state: UNKNOWN.into() });
    }

    #[test]
    fn a_refused_commit_record_puts_the_row_back_and_a_second_commit_cannot_start_from_pending() {
        let mut s = store();
        s.move_run_item("run_1", 1, &[PENDING], RUNNING, None).unwrap();
        let mut o = Row::new("run_1", 1);
        // A commit with no approval asked first is refused.
        assert!(!o.commit_begins(&mut s));
        o.approval_asked(&mut s);
        assert!(o.commit_begins(&mut s));
        o.commit_aborted(&mut s);
        assert_eq!(states(&s)[0], AWAITING);
    }

    #[test]
    fn the_stop_flag_ends_the_run_between_rows() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let flag = std::cell::Cell::new(false);
        let stop = || flag.get();
        let out = run_rows(&mut s, &params(&rows, &stop), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            flag.set(true);
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Ended);
        assert_eq!(states(&s), ["done", "pending", "pending"]);
    }

    #[test]
    fn a_different_file_cannot_resume_the_run() {
        let src = source_json("aaaa", 3, true, &[("n".to_string(), 2usize)].into());
        assert_eq!(check_same_file(&src, "aaaa").unwrap().map["n"], 2);
        assert!(check_same_file(&src, "bbbb").is_err());
        assert!(check_same_file("shell", "aaaa").is_err());
    }

    #[test]
    fn a_run_saved_with_column_names_is_refused_in_plain_words() {
        let old = r#"{"kind":"csv","sha256":"aaaa","rows":1,"header":true,"map":{"n":"Secret Cell"}}"#;
        let e = check_same_file(old, "aaaa").unwrap_err();
        assert!(e.contains("older version") && !e.contains("Secret Cell"), "{e}");
    }

    #[test]
    fn a_saved_run_holds_no_first_row_cell() {
        let (s, _dir) = store_with_open_run();
        let saved = s.run_info("run_a").unwrap().unwrap().2;
        assert!(!saved.contains("Name"), "{saved}");
        let v: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(v["map"]["n"], 1);
    }

    #[test]
    fn a_file_that_changed_since_the_read_is_refused_without_a_cell_in_the_error() {
        let (mut s, db_path) = store_with_path();
        let dir = db_path.parent().unwrap().to_path_buf();
        s.finish_run("run_1", "ended").unwrap();
        s.save_task("tsk_x", "Test task", GATED, 2).unwrap();
        let read = csv::fingerprint(b"Old Cell\nZed Synthetic\n");
        let path = dir.join("changed.csv");
        std::fs::write(&path, "New Cell\nZed Synthetic\n").unwrap();
        let inputs = csv::task_inputs(&json!({"inputs":[{"name":"n","type":"text"}]}));
        let map = [("n".to_string(), 1usize)].into();
        let e = start_or_resume(&mut s, &path, "tsk_x", 1, &inputs, true, &map, &read, "run_c", 5).unwrap_err();
        assert!(e.contains("changed since you read it") && !e.contains("Cell"), "{e}");
        assert_nothing_written(&s, "run_c");
    }

    /// A start of `tsk_x` over a synthetic file written beside the store.
    fn start(s: &mut Store, dir: &std::path::Path, text: &str, version: i64, id: &str) -> Result<Loaded, String> {
        let path = dir.join(format!("{id}.csv"));
        std::fs::write(&path, text).unwrap();
        let inputs = csv::task_inputs(&json!({"inputs":[{"name":"n","type":"text"}]}));
        let map = [("n".to_string(), 1usize)].into();
        start_or_resume(s, &path, "tsk_x", version, &inputs, true, &map, &csv::fingerprint(text.as_bytes()), id, 5)
    }

    const FILE: &str = "Name\nZed Synthetic\n";

    /// A store whose only unfinished list run is `run_a`: version 1 over `FILE`.
    fn store_with_open_run() -> (Store, std::path::PathBuf) {
        let (mut s, db_path) = store_with_path();
        let dir = db_path.parent().unwrap().to_path_buf();
        s.finish_run("run_1", "ended").unwrap();
        s.save_task("tsk_x", "Test task", GATED, 2).unwrap();
        assert!(!start(&mut s, &dir, FILE, 1, "run_a").unwrap().resumed);
        (s, dir)
    }

    fn assert_nothing_written(s: &Store, id: &str) {
        assert!(s.run_info(id).unwrap().is_none());
        assert!(s.run_items(id).unwrap().is_empty());
    }

    #[test]
    fn an_unfinished_run_refuses_every_start_but_its_own_version_and_file() {
        let (mut s, dir) = store_with_open_run();
        let others = [(FILE, 2), ("Name\r\nZed Synthetic\r\n", 1), ("Name\nOther Synthetic\n", 1), ("Name\n\n", 2)];
        for (text, version) in others {
            let why = start(&mut s, &dir, text, version, "run_b").unwrap_err();
            assert!(why.contains("run_a (version 1)") && why.contains("end it"), "{why}");
            assert!(!why.contains("Synthetic"), "no cell value: {why}");
            assert_nothing_written(&s, "run_b");
        }
        let again = start(&mut s, &dir, FILE, 1, "run_b").unwrap();
        assert!(again.resumed && again.run == "run_a");
        assert_nothing_written(&s, "run_b");
        end_run(&mut s, "run_a", "Test Officer", 9).unwrap();
        let next = start(&mut s, &dir, FILE, 2, "run_b").unwrap();
        assert!(!next.resumed && next.run == "run_b");
        assert_eq!(s.run_items("run_b").unwrap().len(), 1);
    }

    #[test]
    fn the_check_inside_the_insert_refuses_a_second_store_and_leaves_other_tasks_alone() {
        let (mut s, dir) = store_with_open_run();
        let mut other = Store::open(&dir.join("s.db"), &Fixed([9u8; 32])).unwrap();
        let blocked = other.start_list_run("run_b", "tsk_x", 2, "{}", 3, 6).unwrap();
        assert_eq!(blocked.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["run_a"]);
        assert_nothing_written(&s, "run_b");
        s.save_task("tsk_y", "Other", GATED, 3).unwrap();
        assert!(other.start_list_run("run_y", "tsk_y", 1, "{}", 1, 6).unwrap().is_empty());
    }

    #[test]
    fn two_unfinished_runs_left_by_the_old_bug_neither_resume_nor_run() {
        let (mut s, dir) = store_with_open_run();
        // As the old code did it: a second run over the same file, on a new version.
        let source = s.run_info("run_a").unwrap().unwrap().2;
        s.save_task("tsk_x", "Test task", GATED, 2).unwrap();
        s.start_run("run_b", "tsk_x", 2, &source, 7).unwrap();
        s.create_run_items("run_b", 1).unwrap();
        s.move_run_item("run_a", 1, &[PENDING], COMMITTING, None).unwrap();
        for version in [1, 2, 3] {
            let why = start(&mut s, &dir, FILE, version, "run_c").unwrap_err();
            assert!(why.contains("run_a (version 1)") && why.contains("run_b (version 2)"), "{why}");
            assert!(why.contains("end all but one"), "{why}");
            assert_nothing_written(&s, "run_c");
        }
        // "Open and resume" goes straight to run_rows: refused too, with every row left as it was.
        let rows = vec![json!({})];
        let never = || false;
        for id in ["run_a", "run_b"] {
            let mut p = params(&rows, &never);
            p.run = id;
            let why = run_rows(&mut s, &p, &mut |_, _, _, _| panic!("must not run")).unwrap_err();
            assert!(why.contains("run_a (version 1)") && why.contains("run_b (version 2)"), "{why}");
        }
        assert_eq!(s.item_state("run_a", 1).unwrap().unwrap(), COMMITTING);
        end_run(&mut s, "run_a", "Test Officer", 9).unwrap();
        let mut p = params(&rows, &never);
        p.run = "run_b";
        let out = run_rows(&mut s, &p, &mut finishes_approved).unwrap();
        assert_eq!(out, Outcome::Finished);
    }

    #[test]
    fn a_finished_run_is_not_reopened_for_a_retry_while_a_newer_run_is_unfinished() {
        let (mut s, dir) = store_with_open_run();
        s.move_run_item("run_a", 1, &[PENDING], REJECTED, None).unwrap();
        s.finish_run("run_a", "finished").unwrap();
        start(&mut s, &dir, FILE, 1, "run_b").unwrap();
        let rows = vec![json!({})];
        let never = || false;
        let mut p = params(&rows, &never);
        p.run = "run_a";
        p.from = Some(1);
        assert!(run_rows(&mut s, &p, &mut |_, _, _, _| panic!("must not run")).is_err());
        assert_eq!(s.item_state("run_a", 1).unwrap().unwrap(), REJECTED);
        assert_eq!(s.run_info("run_a").unwrap().unwrap().3, "finished");
        assert_eq!(s.audit_count().unwrap(), 0);
    }

    #[test]
    fn only_an_awaiting_row_can_begin_to_commit_and_only_one_observer_gets_it() {
        let mut s = store();
        s.move_run_item("run_1", 1, &[PENDING], RUNNING, None).unwrap();
        let mut a = Row::new("run_1", 1);
        let mut b = Row::new("run_1", 1);
        // Not asked yet: refused.
        assert!(!a.commit_begins(&mut s));
        a.approval_asked(&mut s);
        assert!(a.commit_begins(&mut s));
        // A second observer on the same row finds it committing and is refused, whether or not it asked.
        b.approval_asked(&mut s);
        assert!(!b.commit_begins(&mut s));
        // The first may take a later step of its own row.
        assert!(a.commit_begins(&mut s));
        assert_eq!(states(&s)[0], COMMITTING);
    }

    #[test]
    fn a_later_step_whose_record_fails_after_an_earlier_step_acted_leaves_the_row_unknown() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st)); // step 1 approved, recorded, acted on
            obs.approval_asked(st);
            assert!(obs.commit_begins(st)); // step 2 approved ...
            obs.commit_aborted(st); // ... but its record could not be written
            Ok(json!({"outcome":"diverged","step":"s2"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 1, state: UNKNOWN.into() });
        assert_eq!(states(&s)[0], UNKNOWN);
        // It is not retryable from the screen: a retry is for diverged or rejected rows only.
        assert!(officer_answer(&mut s, "run_1", 1, Answer::Retry, "Test Officer", 1).is_err());
        let mut p = params(&rows, &never);
        p.from = Some(1);
        let out = run_rows(&mut s, &p, &mut |_, _, _, _| panic!("must not run")).unwrap();
        assert_eq!(out, Outcome::Blocked { unknown: vec![1], diverged: vec![] });
    }

    #[test]
    fn a_refused_approval_after_a_real_one_ends_the_row_unknown_even_when_reported_finished() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows[..3], &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st)); // step 1: a real yes, recorded
            obs.approval_asked(st); // step 2: the officer says no
            obs.approval_refused(st); // ... and the executor records approved anyway
            assert!(!obs.commit_begins(st), "nothing more is accepted for the row");
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 1, state: UNKNOWN.into() });
        assert_eq!(states(&s)[0], UNKNOWN);
    }

    #[test]
    fn a_first_step_whose_record_fails_goes_back_and_ends_diverged_with_nothing_done() {
        let mut s = store();
        let rows = vec![json!({}); 1];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows[..1], &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            obs.commit_aborted(st);
            Ok(json!({"outcome":"diverged","step":"s1"}))
        });
        // (the run has 3 rows, so the call is refused before it starts: use the matching rows)
        assert!(out.is_err());
        let rows = vec![json!({}); 3];
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            obs.commit_aborted(st);
            Ok(json!({"outcome":"diverged","step":"s1"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 1, state: DIVERGED.into() });
    }

    #[test]
    fn a_run_held_by_a_live_holder_is_not_recovered_run_or_answered_by_another_store() {
        let (mut a, db_dir) = store_with_path();
        // A second store on the same database, as a second window or process would have.
        let rows = vec![json!({}); 3];
        let never = || false;
        let mut b = Store::open(&db_dir, &Fixed([9u8; 32])).unwrap();
        let mut inner = None;
        let out = run_rows(&mut a, &params(&rows, &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            if inner.is_none() {
                // Row 1 is committing, held by a.
                // b tries to take the run while a is live: refused, and row 1 is not reset.
                inner = Some((
                    run_rows(&mut b, &params(&rows, &never), &mut |_, _, _, _| panic!("b must not run")).is_err(),
                    settle_orphans(&mut b, "run_1").is_ok(),
                    officer_answer(&mut b, "run_1", 1, Answer::MarkDone, "Test Officer", 1).is_err(),
                    b.item_state("run_1", 1).unwrap(),
                ));
            }
            Ok(json!({"outcome":"finished"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Finished);
        let (refused, orphans_ok, answer_refused, seen) = inner.unwrap();
        assert!(refused && orphans_ok && answer_refused);
        assert_eq!(seen.as_deref(), Some(COMMITTING), "the live run's row was left alone");
        // Once a is done, b may take the run.
        assert!(b.lease_run("run_1").unwrap().is_some());
    }

    #[test]
    fn a_stop_before_the_commit_puts_the_row_back_and_a_stop_after_it_leaves_it_unknown() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            Ok(json!({"outcome":"stopped","step":"s1"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Ended);
        assert_eq!(states(&s), ["pending", "pending", "pending"]);
        let out = run_rows(&mut s, &params(&rows, &never), &mut |st, _, _, obs| {
            obs.approval_asked(st);
            assert!(obs.commit_begins(st));
            Ok(json!({"outcome":"stopped","step":"s1"}))
        })
        .unwrap();
        assert_eq!(out, Outcome::Stopped { item: 1, state: UNKNOWN.into() });
    }

    fn trail(s: &Store) -> String {
        s.export_audit().unwrap()
    }

    #[test]
    fn an_answer_is_refused_while_another_holder_has_the_run_and_nothing_is_written() {
        let (a, path) = store_with_path();
        a.move_run_item("run_1", 1, &[PENDING], DIVERGED, None).unwrap();
        let before = trail(&a);
        let _held = a.lease_run("run_1").unwrap().expect("the first holder takes the lease");
        let mut b = Store::open(&path, &Fixed([9u8; 32])).unwrap();
        let err = officer_answer(&mut b, "run_1", 1, Answer::Skip, "Test Officer", 1).unwrap_err();
        assert!(err.contains("the run is going"), "{err}");
        assert_eq!(b.item_state("run_1", 1).unwrap().as_deref(), Some(DIVERGED), "the row was not touched");
        assert_eq!(trail(&b), before, "no record was written");
    }

    #[test]
    fn a_failed_audit_write_leaves_the_row_as_it_was() {
        let (mut s, path) = store_with_path();
        s.move_run_item("run_1", 1, &[PENDING], DIVERGED, None).unwrap();
        // Another connection makes every audit insert fail, as a full disk or a locked file would.
        let raw = rusqlite::Connection::open(&path).unwrap();
        let key: String = [9u8; 32].iter().map(|b| format!("{b:02x}")).collect();
        raw.pragma_update(None, "key", format!("x'{key}'")).unwrap();
        raw.execute_batch("CREATE TRIGGER fail_audit BEFORE INSERT ON audit BEGIN SELECT RAISE(ABORT, 'disk full'); END;").unwrap();
        let before = trail(&s);
        assert!(officer_answer(&mut s, "run_1", 1, Answer::Skip, "Test Officer", 1).is_err());
        assert_eq!(s.item_state("run_1", 1).unwrap().as_deref(), Some(DIVERGED), "the row did not move");
        assert_eq!(trail(&s), before);
    }

    #[test]
    fn retrying_a_diverged_or_rejected_row_is_an_audited_officer_act() {
        let mut s = store();
        let rows = vec![json!({}); 3];
        let never = || false;
        run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| Ok(json!({"outcome":"diverged"}))).unwrap();
        let mut p = params(&rows, &never);
        p.from = Some(1);
        run_rows(&mut s, &p, &mut finishes_approved).unwrap();
        let export = s.export_audit().unwrap();
        let marks: Vec<Value> = export.lines().skip(1).map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|r| r["event"] == "item_marked_by_officer").collect();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0]["item"], 1);
        assert_eq!(marks[0]["shown"], "Row 1 asked again");
        s.verify_audit().unwrap();
    }
}
