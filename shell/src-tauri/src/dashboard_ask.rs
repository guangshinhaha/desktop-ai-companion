//! The officer's request for a dashboard (#184): the shell side. One press is one model call, through the same
//! reviewed host as the idea cards (`idea_ask::IdeasHost`, so the one call reaches `Gate::model_call` and no
//! other path does). What is sent is the request text and nothing else: no item, run, title or count. The
//! background process may do three things and nothing else: ask for the gate, say what view it found, and
//! nothing more. The reply is checked again here (`dashboard::parse`) and only a view made of known parts is
//! saved. Prototype build only. The request can hold personal data: no error here carries it.

use crate::dashboard::{clean_request, parse};
use crate::idea_ask::{IdeasHost, Waiting};
use crate::service::StdioService;
use crate::store::Store;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a press did not run. Words only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskError {
    /// An earlier press is still running.
    Busy,
    /// The request was empty, too long or held a character that has no place in one line. Nothing was sent.
    Request,
    /// `MAX_VIEWS` views are saved. Nothing was sent.
    Full,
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
            AskError::Request => "request",
            AskError::Full => "full",
            AskError::Unavailable => "unavailable",
            AskError::BadReply => "bad_reply",
            AskError::Store => "store",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The saved view's id, when a view came back and passed.
    pub saved: Option<i64>,
    /// The model answered but its description had a part that is not allowed, so nothing was saved.
    pub rejected: bool,
    pub waiting: Option<Waiting>,
}

impl Asked {
    pub fn to_json(&self) -> Value {
        json!({
            "status": "done", "saved": self.saved, "rejected": self.rejected,
            "waiting": self.waiting.as_ref().map(|w| json!({ "why": w.why, "resumes_at": w.resumes_at })),
        })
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

/// One press. Nothing is sent when the request is not one plain line or the store is full of views, and nothing
/// is saved when the model was not asked, its answer was thrown away, or its description is not made of known parts.
pub fn ask(open: &dyn Fn() -> Result<Store, AskError>, service: &StdioService, host: &IdeasHost<'_>, request: &str, now: i64) -> Result<Asked, AskError> {
    let _one_at_a_time = Held::take()?;
    let request = clean_request(request).ok_or(AskError::Request)?;
    if open()?.dashboards_full().map_err(|_| AskError::Store)? {
        return Err(AskError::Full);
    }
    let mut out = Asked { saved: None, rejected: false, waiting: None };
    let result = service.session("dashboard", &json!({ "request": request }), host).map_err(|_| AskError::Unavailable)?;
    // Only a call the gate allowed and kept can produce a view; the shell's own count decides, not the process's word.
    if let Some(r) = host.refusal() {
        if r.kind == "store" {
            return Err(AskError::Store);
        }
        out.waiting = Some(Waiting { why: if r.kind == "capped" { "capped" } else { "stopped" }, resumes_at: r.resumes_at });
        return Ok(out);
    }
    if host.kept() != 1 || !matches!(result.get("stopped"), Some(Value::Null) | None) {
        return Err(AskError::BadReply);
    }
    let Some(view) = result.get("view") else { return Err(AskError::BadReply) };
    // The process is not trusted with what the model said: the description is checked again here, and what is
    // saved is built from the allowed words, not from the reply.
    match parse(view) {
        Ok(v) => {
            out.saved = open()?.save_dashboard(&v, now).map_err(|_| AskError::Store)?;
            if out.saved.is_none() {
                return Err(AskError::Full);
            }
        }
        Err(_) => out.rejected = true,
    }
    Ok(out)
}
