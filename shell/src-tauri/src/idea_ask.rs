//! The officer's press on "Look for ideas" (#183): the shell side of the model-written idea cards. It sends the
//! open to-dos that may be sent (`Store::model_idea_candidates`), lets the background process make one model call
//! through the gate, checks what comes back with `idea_model::check` and writes only what passes, as `proposed`
//! cards. The process may do three things and nothing else: ask for the gate, say what it found, and nothing
//! more. It gets no relay, no token and no key. Prototype build only. To-do titles are personal data: no error
//! here carries one.

use crate::background::{Gate, Refused};
use crate::idea_model::{check, Candidate};
use crate::service::{ModelRefusal, StdioService, SyncHost};
use crate::store::Store;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

/// Why a press did not run. Words only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskError {
    /// An earlier press is still running.
    Busy,
    /// The process could not be reached.
    Unavailable,
    /// The process answered with something that was not a result.
    BadReply,
    Store,
}

impl AskError {
    pub fn kind(self) -> &'static str {
        match self {
            AskError::Busy => "busy",
            AskError::Unavailable => "unavailable",
            AskError::BadReply => "bad_reply",
            AskError::Store => "store",
        }
    }
}

/// Why the model was not asked, or its answer not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// `stopped` (the switch) or `capped` (today's calls are used).
    pub why: &'static str,
    pub resumes_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// To-dos shown to the model.
    pub sent: usize,
    /// Cards written.
    pub made: usize,
    /// Entries in the reply that did not pass.
    pub dropped: usize,
    pub waiting: Option<Waiting>,
}

impl Asked {
    pub fn to_json(&self) -> Value {
        json!({
            "status": "done", "sent": self.sent, "made": self.made, "dropped": self.dropped,
            "waiting": self.waiting.as_ref().map(|w| json!({ "why": w.why, "resumes_at": w.resumes_at })),
        })
    }
}

/// The process's view of the shell for one ask: the gate for its one model call, and nothing else. Dashboards
/// (#184) use this same host, so there is one reviewed place a one-press-one-call request reaches the gate. The
/// ideas request makes no Google request, so a line from it is refused. The host keeps count of what the gate
/// said, because only a call the gate allowed and kept may produce a card, whatever the process then returns.
pub struct IdeasHost<'a> {
    gate: &'a Gate,
    now: &'a (dyn Fn() -> i64 + Sync),
    /// Whether the process has already asked once in this press. One press is one call, whatever the process
    /// asks for: a second ask is refused here and never reaches the gate.
    asked: AtomicBool,
    /// Calls the gate let through and whose reply it kept.
    kept: AtomicU32,
    /// What the gate said when it refused a call, or threw a reply away.
    refused: Mutex<Option<ModelRefusal>>,
}

impl<'a> IdeasHost<'a> {
    pub fn new(gate: &'a Gate, now: &'a (dyn Fn() -> i64 + Sync)) -> IdeasHost<'a> {
        IdeasHost { gate, now, asked: AtomicBool::new(false), kept: AtomicU32::new(0), refused: Mutex::new(None) }
    }

    /// How many calls the gate let through with their reply kept in this press.
    pub fn kept(&self) -> u32 {
        self.kept.load(Ordering::Acquire)
    }

    /// What the gate said when it refused the call or threw its reply away, if it did.
    pub fn refusal(&self) -> Option<ModelRefusal> {
        self.refused.lock().ok().and_then(|g| *g)
    }
}

impl SyncHost for IdeasHost<'_> {
    fn line(&self, _line: &Value) -> Value {
        json!({ "ok": false, "error": "refused" })
    }

    fn model_call(&self, during: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), ModelRefusal> {
        // One press, one call. The refusal is not recorded: the first call's outcome is what the press reports.
        if self.asked.swap(true, Ordering::AcqRel) {
            return Err(ModelRefusal { kind: "stopped", resumes_at: None });
        }
        // `Gate::model_call` is the one place a background model call is made (#175).
        let out = self.gate.model_call((self.now)(), |stopped| during(stopped));
        match out {
            Ok(()) => {
                self.kept.fetch_add(1, Ordering::AcqRel);
                Ok(())
            }
            Err(r) => {
                let said = match r {
                    Refused::Stopped => ModelRefusal { kind: "stopped", resumes_at: None },
                    Refused::Capped { resumes_at } => ModelRefusal { kind: "capped", resumes_at: Some(resumes_at) },
                    Refused::Store => ModelRefusal { kind: "store", resumes_at: None },
                };
                if let Ok(mut g) = self.refused.lock() {
                    *g = Some(said);
                }
                Err(said)
            }
        }
    }
}

static RUNNING: AtomicBool = AtomicBool::new(false);

struct Held;

impl Held {
    fn take() -> Result<Held, AskError> {
        RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).map(|_| Held).map_err(|_| AskError::Busy)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}

/// One press. Nothing is sent when there is nothing to send, and nothing is written when the model was not
/// asked or its answer was thrown away.
pub fn ask(open: &dyn Fn() -> Result<Store, AskError>, service: &StdioService, host: &IdeasHost<'_>, now: i64) -> Result<Asked, AskError> {
    let _one_at_a_time = Held::take()?;
    let sent: Vec<Candidate> = open()?.model_idea_candidates().map_err(|_| AskError::Store)?;
    let mut out = Asked { sent: sent.len(), made: 0, dropped: 0, waiting: None };
    if sent.is_empty() {
        return Ok(out);
    }
    let todos: Vec<Value> = sent.iter().map(|c| json!({ "id": c.id, "title": c.title })).collect();
    let result = service.session("ideas", &json!({ "todos": todos }), host).map_err(|_| AskError::Unavailable)?;
    // Only a call the gate allowed and kept can produce a card. What the process then says is not used if the
    // gate refused, threw the reply away, or never let a call through: the shell's own count decides, not the
    // process's word. A refusal says why from the gate's own answer.
    let refusal = host.refused.lock().ok().and_then(|g| *g);
    if let Some(r) = refusal {
        if r.kind == "store" {
            return Err(AskError::Store);
        }
        out.waiting = Some(Waiting { why: if r.kind == "capped" { "capped" } else { "stopped" }, resumes_at: r.resumes_at });
        return Ok(out);
    }
    if host.kept.load(Ordering::Acquire) != 1 || !matches!(result.get("stopped"), Some(Value::Null) | None) {
        return Err(AskError::BadReply);
    }
    let ideas = result.get("ideas").filter(|v| v.is_array()).ok_or(AskError::BadReply)?;
    // The process is not trusted with what the model said: the reply is checked again here.
    let checked = check(&json!({ "ideas": ideas }), &sent);
    out.dropped = checked.dropped + result.pointer("/counts/rejected").and_then(Value::as_u64).unwrap_or(0) as usize;
    out.made = open()?.apply_model_ideas(&checked.ideas, now).map_err(|_| AskError::Store)?;
    Ok(out)
}
