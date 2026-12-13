//! The prototype's background process (#219, decisions 0009 and 0011). Chat goes to `service/` over its
//! stdin and stdout: no port, no URL, no `COMPANION_SERVICE_URL`. The shell starts the process on the first
//! chat, from a fixed Node with a cleared environment, and starts it again when it has stopped. It holds no
//! model credential: the only route behind it is a mock (key code is #168).
//!
//! Prototype build only. The officer build keeps the HTTP path in `chat.rs`.

use crate::chat::{Proposal, SendError, Service};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Node, fixed when the shell is built: `COMPANION_NODE` if set then, otherwise the Homebrew path. Never read
/// at run time and never looked up through `PATH`, so nothing earlier in `PATH` can stand in for it (0009 item 6).
pub const NODE_PATH: &str = match option_env!("COMPANION_NODE") {
    Some(p) => p,
    None => "/opt/homebrew/bin/node",
};

/// The service script, in this checkout. Bundling it comes with signing (#165) or M4.
pub const SCRIPT_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../service/src/main.ts");

/// The service stops after this long with no request; the shell starts it again on the next turn.
const IDLE: Duration = Duration::from_secs(300);
/// Longest the service may go silent in the middle of a reply.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(30);
/// A request line may not be longer than this (the service refuses more). Checked here, before anything is sent.
const MAX_LINE: usize = 1_000_000;
/// How long to wait for a child whose stdout closed to say how it exited.
const EXIT_WAIT: Duration = Duration::from_secs(2);

enum Msg {
    Line(String),
    End,
}

struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Msg>,
    pid: u32,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Closing stdin ends a healthy child; the kill is for one that is stuck.
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct StdioService {
    node: PathBuf,
    script: PathBuf,
    idle: Duration,
    chunk_timeout: Duration,
    next_id: AtomicU64,
    /// Where the child's stderr goes instead of this process's own. For a test that searches it.
    stderr_to: Option<PathBuf>,
    state: Mutex<Option<Running>>,
}

enum Wrote {
    Yes,
    /// The pipe is closed or broken: the process is gone, and nothing reached it.
    No,
    /// The process did not take the request within the silence limit.
    TimedOut,
}

enum Reply {
    Done(Option<Proposal>),
    /// A failure. `keep` is whether the process is still usable for the next turn.
    Failed(SendError, bool),
    /// The process ended before any reply line came back.
    Nothing,
}

impl StdioService {
    /// Both paths must be absolute: a name would be looked up through `PATH`, a relative path through the
    /// working directory.
    pub fn new(node: &Path, script: &Path, idle: Duration) -> Result<StdioService, SendError> {
        StdioService::with_limits(node, script, idle, CHUNK_TIMEOUT)
    }

    /// For tests: a shorter silence limit too.
    pub fn with_limits(node: &Path, script: &Path, idle: Duration, chunk_timeout: Duration) -> Result<StdioService, SendError> {
        if !node.is_absolute() || !script.is_absolute() {
            return Err(SendError::NotConfigured);
        }
        Ok(StdioService::build(node, script, idle, chunk_timeout))
    }

    /// The service this build ships with. A relative `COMPANION_NODE` is not refused here but at the first
    /// turn, which then ends as `Unreachable` (see `spawn`).
    pub fn prototype() -> StdioService {
        StdioService::build(Path::new(NODE_PATH), Path::new(SCRIPT_PATH), IDLE, CHUNK_TIMEOUT)
    }

    fn build(node: &Path, script: &Path, idle: Duration, chunk_timeout: Duration) -> StdioService {
        StdioService {
            node: node.to_path_buf(),
            script: script.to_path_buf(),
            idle,
            chunk_timeout,
            next_id: AtomicU64::new(1),
            stderr_to: None,
            state: Mutex::new(None),
        }
    }

    /// Sends the child's stderr (metadata lines only) to a file, so a test can search it.
    pub fn with_stderr_file(mut self, path: &Path) -> StdioService {
        self.stderr_to = Some(path.to_path_buf());
        self
    }

    /// The process id of the child this service holds, if it has started one.
    pub fn pid(&self) -> Option<u32> {
        self.state.lock().ok()?.as_ref().map(|r| r.pid)
    }

    /// Whether the child is alive right now.
    pub fn running(&self) -> bool {
        match self.state.lock() {
            Ok(mut g) => g.as_mut().is_some_and(|r| matches!(r.child.try_wait(), Ok(None))),
            Err(_) => false,
        }
    }

    fn spawn(&self) -> Result<Running, SendError> {
        if !self.node.is_absolute() || !self.script.is_absolute() {
            return Err(SendError::Unreachable);
        }
        let ms = self.idle.as_millis().clamp(1, 999_999_999);
        let mut child = Command::new(&self.node)
            .arg(&self.script)
            .arg(format!("--idle-ms={ms}"))
            // Nothing from the shell's environment reaches it: not a key, not a proxy, not NODE_OPTIONS.
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "en_US.UTF-8")
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Metadata only, so it is safe to show where the shell's own stderr goes.
            .stderr(match self.stderr_to.as_ref().and_then(|p| std::fs::File::create(p).ok()) {
                Some(f) => Stdio::from(f),
                None => Stdio::inherit(),
            })
            .spawn()
            .map_err(|_| SendError::Unreachable)?;
        let (stdin, stdout) = match (child.stdin.take(), child.stdout.take()) {
            (Some(i), Some(o)) => (i, o),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SendError::Unreachable);
            }
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(l) => {
                        if tx.send(Msg::Line(l)).is_err() {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(Msg::End);
        });
        let pid = child.id();
        Ok(Running { child, stdin: Some(stdin), rx, pid })
    }

    /// Writes the request on a helper thread, so a child that has stopped reading stdin (a full pipe) cannot
    /// hold the turn, and the chat lock, forever. On a timeout the child is killed, which ends the helper.
    fn write_line(&self, run: &mut Running, line: &str) -> Wrote {
        let Some(mut stdin) = run.stdin.take() else { return Wrote::No };
        let mut data = line.as_bytes().to_vec();
        data.push(b'\n');
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let ok = stdin.write_all(&data).and_then(|_| stdin.flush()).is_ok();
            let _ = tx.send((ok, stdin));
        });
        match rx.recv_timeout(self.chunk_timeout) {
            Ok((true, stdin)) => {
                run.stdin = Some(stdin);
                Wrote::Yes
            }
            Ok((false, _)) => Wrote::No,
            Err(_) => {
                let _ = run.child.kill();
                Wrote::TimedOut
            }
        }
    }

    fn read_reply(&self, run: &mut Running, id: u64, on_text: &mut dyn FnMut(&str)) -> Reply {
        let mut any = false;
        let mut proposal: Option<Proposal> = None;
        loop {
            let line = match run.rx.recv_timeout(self.chunk_timeout) {
                Ok(Msg::Line(l)) => l,
                Ok(Msg::End) | Err(RecvTimeoutError::Disconnected) => {
                    return if any { Reply::Failed(SendError::ReplyFailed, false) } else { Reply::Nothing };
                }
                // Silent too long: end it. The process is killed when it is dropped.
                Err(RecvTimeoutError::Timeout) => return Reply::Failed(SendError::ReplyFailed, false),
            };
            any = true;
            let v: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => return Reply::Failed(SendError::ReplyFailed, false),
            };
            if let Some(kind) = v.get("error").and_then(|e| e.get("kind")).and_then(Value::as_str) {
                // An error with no id is a framing error: the process is exiting.
                let ours = v.get("id").and_then(Value::as_u64) == Some(id);
                let err = match kind {
                    "above_ceiling" => SendError::AboveCeiling,
                    "bad_request" => SendError::BadMessages,
                    _ => SendError::ReplyFailed,
                };
                return Reply::Failed(err, ours);
            }
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                return Reply::Failed(SendError::ReplyFailed, false);
            }
            if let Some(t) = v.get("text").and_then(Value::as_str) {
                on_text(t);
            }
            // The first suggestion counts; the shell checks its title again before it is saved.
            if proposal.is_none() {
                proposal = v.get("propose").and_then(|p| p.get("title")).and_then(Value::as_str).map(|t| Proposal { title: t.to_string() });
            }
            if v.get("done") == Some(&Value::Bool(true)) {
                return Reply::Done(proposal);
            }
        }
    }
}

// ---------------------------------------------------------------- a session: the process asks the shell (#174)

/// Why the shell would not let a background model call be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelRefusal {
    /// `stopped`, `capped` or `store`: the word the process reads.
    pub kind: &'static str,
    pub resumes_at: Option<i64>,
}

/// What the shell does for a process that is running a long request (decision 0017 sections 5 and 2). The
/// process holds no token and makes no model call of its own accord: it asks.
pub trait SyncHost {
    /// One Google request or hash line, as `Relay::handle` takes it. The answer is whatever it returns.
    fn line(&self, line: &Value) -> Value;
    /// One background model call. `during` is handed a probe that turns true when the stop switch is thrown,
    /// and runs only if the call is allowed (`background::Gate::model_call`). `Ok` means the call ran and its
    /// reply may be used; a reply that came back after the switch was thrown is `Err`.
    fn model_call(&self, during: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), ModelRefusal>;
}

/// How long the shell waits on one model call, in silences of `chunk_timeout`, before it gives up on the process.
const MODEL_WAIT_FACTOR: u32 = 4;
/// How often the shell looks at the stop switch while a model call runs.
const PROBE_EVERY: Duration = Duration::from_millis(100);

fn answer_line(seq: u64, mut body: Value) -> String {
    body["answer"] = json!(seq);
    body.to_string()
}

impl StdioService {
    /// Runs one request that needs the shell's help, to its end, and returns its `result`. The process sends
    /// `ask` lines (a Google request, or a model slot); the shell answers each with an `answer` line. Nothing
    /// else crosses: no token, no key. A process that asks for anything else, speaks out of turn or goes quiet
    /// is dropped, and the request fails.
    pub fn session(&self, method: &str, params: &Value, host: &dyn SyncHost) -> Result<Value, SendError> {
        let mut state = self.state.lock().map_err(|_| SendError::Unreachable)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let line = json!({ "id": id, "method": method, "params": params }).to_string();
        if line.len() > MAX_LINE {
            return Err(SendError::TooLong);
        }
        for attempt in 0..2 {
            if state.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))) {
                *state = None;
            }
            if state.is_none() {
                *state = Some(self.spawn()?);
            }
            let run = state.as_mut().ok_or(SendError::Unreachable)?;
            match self.write_line(run, &line) {
                Wrote::Yes => {}
                Wrote::TimedOut => {
                    *state = None;
                    return Err(SendError::Unreachable);
                }
                Wrote::No => {
                    *state = None;
                    if attempt == 0 {
                        continue;
                    }
                    return Err(SendError::Unreachable);
                }
            }
            return match self.read_session(run, id, host) {
                Ok(v) => Ok(v),
                Err((e, keep)) => {
                    if !keep {
                        *state = None;
                    }
                    Err(e)
                }
            };
        }
        Err(SendError::Unreachable)
    }

    /// `Err((why, keep))`: `keep` is whether the process is still fit for the next request.
    fn read_session(&self, run: &mut Running, id: u64, host: &dyn SyncHost) -> Result<Value, (SendError, bool)> {
        let dead = || (SendError::ReplyFailed, false);
        let mut result: Option<Value> = None;
        loop {
            let line = match run.rx.recv_timeout(self.chunk_timeout) {
                Ok(Msg::Line(l)) => l,
                Ok(Msg::End) | Err(_) => return Err(dead()),
            };
            let v: Value = serde_json::from_str(&line).map_err(|_| dead())?;
            if let Some(kind) = v.get("error").and_then(|e| e.get("kind")).and_then(Value::as_str) {
                let ours = v.get("id").and_then(Value::as_u64) == Some(id);
                let err = if kind == "bad_request" { SendError::BadMessages } else { SendError::ReplyFailed };
                return Err((err, ours));
            }
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                return Err(dead());
            }
            if let Some(ask) = v.get("ask") {
                let seq = ask.get("seq").and_then(Value::as_u64).ok_or_else(dead)?;
                if let Some(line) = ask.get("line") {
                    let reply = host.line(line);
                    if !matches!(self.write_line(run, &answer_line(seq, json!({ "reply": reply }))), Wrote::Yes) {
                        return Err(dead());
                    }
                } else if ask.get("model").and_then(Value::as_str) == Some("begin") {
                    self.model_slot(run, id, seq, host)?;
                } else {
                    return Err(dead());
                }
            } else if let Some(r) = v.get("result") {
                if result.replace(r.clone()).is_some() {
                    return Err(dead());
                }
            } else if v.get("done") == Some(&Value::Bool(true)) {
                return result.ok_or_else(dead);
            } else {
                return Err(dead());
            }
        }
    }

    /// One model slot: `begin` was asked. The gate decides; if it says go, the process makes the call and
    /// says `end`; the shell then says whether the reply may be used. A switch thrown meanwhile sends `stop`.
    fn model_slot(&self, run: &mut Running, id: u64, begin: u64, host: &dyn SyncHost) -> Result<(), (SendError, bool)> {
        let dead = || (SendError::ReplyFailed, false);
        let mut end: Option<u64> = None;
        let mut broke = false;
        let mut ran = false;
        let wait = self.chunk_timeout * MODEL_WAIT_FACTOR;
        let outcome = host.model_call(&mut |stopped| {
            ran = true;
            if !matches!(self.write_line(run, &answer_line(begin, json!({ "go": true }))), Wrote::Yes) {
                broke = true;
                return;
            }
            let t0 = Instant::now();
            let mut stop_sent = false;
            loop {
                if !stop_sent && stopped() {
                    stop_sent = true;
                    if !matches!(self.write_line(run, &json!({ "stop": true }).to_string()), Wrote::Yes) {
                        broke = true;
                        return;
                    }
                }
                match run.rx.recv_timeout(PROBE_EVERY) {
                    Ok(Msg::Line(l)) => {
                        let v: Option<Value> = serde_json::from_str(&l).ok();
                        let ask = v.as_ref().filter(|v| v.get("id").and_then(Value::as_u64) == Some(id)).and_then(|v| v.get("ask"));
                        match ask.filter(|a| a.get("model").and_then(Value::as_str) == Some("end")).and_then(|a| a.get("seq")).and_then(Value::as_u64) {
                            Some(seq) => end = Some(seq),
                            None => broke = true,
                        }
                        return;
                    }
                    Ok(Msg::End) | Err(RecvTimeoutError::Disconnected) => {
                        broke = true;
                        return;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if t0.elapsed() > wait {
                            broke = true;
                            return;
                        }
                    }
                }
            }
        });
        if broke {
            return Err(dead());
        }
        let (seq, reply) = match (outcome, end) {
            (Ok(()), Some(e)) => (e, json!({ "kept": true })),
            // The call ran and the reply came back, but the switch was thrown: the process throws it away.
            (Err(r), Some(e)) => (e, json!({ "refused": r.kind, "resumes_at": r.resumes_at })),
            // The gate said no, so the process was never told to go.
            (Err(r), None) if !ran => (begin, json!({ "refused": r.kind, "resumes_at": r.resumes_at })),
            _ => return Err(dead()),
        };
        if matches!(self.write_line(run, &answer_line(seq, reply)), Wrote::Yes) {
            Ok(())
        } else {
            Err(dead())
        }
    }
}

/// The exit code of a child whose stdout has closed, waiting briefly for it to finish.
fn exit_code(run: &mut Running) -> Option<i32> {
    let t0 = Instant::now();
    loop {
        match run.child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if t0.elapsed() < EXIT_WAIT => std::thread::sleep(Duration::from_millis(5)),
            _ => return None,
        }
    }
}

impl Service for StdioService {
    fn chat(&self, body: &Value, on_text: &mut dyn FnMut(&str)) -> Result<Option<Proposal>, SendError> {
        let mut state = self.state.lock().map_err(|_| SendError::Unreachable)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let line = json!({ "id": id, "method": "chat", "params": body }).to_string();
        if line.len() > MAX_LINE {
            return Err(SendError::TooLong);
        }
        // Two tries at most. The second is only for a process that stopped (idle, or end of input) before it
        // could read this request, so nothing reached the route the first time.
        for attempt in 0..2 {
            let gone = match state.as_mut() {
                Some(r) => !matches!(r.child.try_wait(), Ok(None)),
                None => false,
            };
            if gone {
                *state = None;
            }
            if state.is_none() {
                *state = Some(self.spawn()?);
            }
            let run = state.as_mut().ok_or(SendError::Unreachable)?;
            match self.write_line(run, &line) {
                Wrote::Yes => {}
                // A child that is alive but not reading: it may have seen part of the request, so no second try.
                Wrote::TimedOut => {
                    *state = None;
                    return Err(SendError::Unreachable);
                }
                Wrote::No => {
                    *state = None;
                    if attempt == 0 {
                        continue;
                    }
                    return Err(SendError::Unreachable);
                }
            }
            match self.read_reply(run, id, on_text) {
                Reply::Done(p) => return Ok(p),
                Reply::Failed(e, keep) => {
                    if !keep {
                        *state = None;
                    }
                    return Err(e);
                }
                Reply::Nothing => {
                    let code = exit_code(run);
                    *state = None;
                    if attempt == 0 && code == Some(0) {
                        continue;
                    }
                    return Err(SendError::Unreachable);
                }
            }
        }
        Err(SendError::Unreachable)
    }
}
