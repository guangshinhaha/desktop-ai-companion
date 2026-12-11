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
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
#[cfg(feature = "own-key")]
use crate::own_key::{self, CallEv, OwnKey, Vault};
#[cfg(feature = "own-key")]
use std::sync::atomic::AtomicBool;
#[cfg(feature = "own-key")]
use std::sync::Arc;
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

/// Longest to wait while a call to the provider is open: above the HTTP timeouts, so the call's own error
/// arrives first.
const CALL_WAIT: Duration = Duration::from_secs(75);

/// The key a turn started with. Nothing in a build without `own-key`.
#[cfg(feature = "own-key")]
type TurnKey = Option<Arc<OwnKey>>;
#[cfg(not(feature = "own-key"))]
type TurnKey = ();

enum Msg {
    Line(String),
    End,
    /// A step of the call to the provider, tagged with the request it belongs to. A stale tag is ignored.
    #[cfg(feature = "own-key")]
    Call(u64, CallEv),
}

struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Msg>,
    /// The call thread posts here, into the same channel as the process's own lines.
    #[allow(dead_code)]
    tx: Sender<Msg>,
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
    call_wait: Duration,
    next_id: AtomicU64,
    state: Mutex<Option<Running>>,
    /// The user's own key. Only `chat_send` attaches one; `prototype()` has none, so tests that start the real
    /// service never read the login keychain.
    #[cfg(feature = "own-key")]
    vault: Option<Arc<Vault>>,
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
            call_wait: CALL_WAIT,
            next_id: AtomicU64::new(1),
            state: Mutex::new(None),
            #[cfg(feature = "own-key")]
            vault: None,
        }
    }

    /// Chat uses the user's own key when this vault holds one. Without a vault, or with no key in it, the
    /// reply is the mock's.
    #[cfg(feature = "own-key")]
    pub fn with_vault(mut self, vault: Arc<Vault>) -> StdioService {
        self.vault = Some(vault);
        self
    }

    #[cfg(feature = "own-key")]
    pub fn has_vault(&self) -> bool {
        self.vault.is_some()
    }

    /// For tests: a shorter wait while a call is open.
    #[cfg(feature = "own-key")]
    pub fn with_call_wait(mut self, wait: Duration) -> StdioService {
        self.call_wait = wait;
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
            .stderr(Stdio::inherit())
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
        let call_tx = tx.clone();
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
        Ok(Running { child, stdin: Some(stdin), rx, tx: call_tx, pid })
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

    /// One turn's wait for the process's lines and, with a key, for the call to the provider.
    fn read_reply(&self, run: &mut Running, id: u64, key: TurnKey, on_text: &mut dyn FnMut(&str)) -> Reply {
        let mut any = false;
        let mut proposal: Option<Proposal> = None;
        let mut call = Call::new(key);
        loop {
            let wait = if call.open { self.call_wait } else { self.chunk_timeout };
            let line = match run.rx.recv_timeout(wait) {
                Ok(Msg::Line(l)) => l,
                Ok(Msg::End) | Err(RecvTimeoutError::Disconnected) => {
                    return if any { Reply::Failed(SendError::ReplyFailed, false) } else { Reply::Nothing };
                }
                #[cfg(feature = "own-key")]
                Ok(Msg::Call(cid, ev)) => {
                    if cid != id || call.dead {
                        continue; // a step of an earlier turn's call, or of one this turn gave up on
                    }
                    if let Some(r) = self.relay(run, id, &mut call, ev) {
                        return r;
                    }
                    continue;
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
                    // The call to the provider failed in a way this side already knows the reason for.
                    "route_failed" => call.failure.take().unwrap_or(SendError::ReplyFailed),
                    _ => SendError::ReplyFailed,
                };
                return Reply::Failed(err, ours);
            }
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                return Reply::Failed(SendError::ReplyFailed, false);
            }
            if let Some(c) = v.get("call") {
                match self.start_call(run, id, &mut call, c) {
                    Ok(()) => continue,
                    Err(r) => return r,
                }
            }
            if let Some(t) = v.get("text").and_then(Value::as_str) {
                if call.echoes(t) {
                    return Reply::Failed(SendError::ReplyFailed, false);
                }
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

    /// The process asked for a call. Only the own-key build answers; any other build ends the process.
    #[cfg(not(feature = "own-key"))]
    fn start_call(&self, _run: &mut Running, _id: u64, _call: &mut Call, _frame: &Value) -> Result<(), Reply> {
        Err(Reply::Failed(SendError::ReplyFailed, false))
    }

    /// The process handed over a request body. One call per turn, only when the turn started with a key, and only
    /// when that key is still the stored one.
    #[cfg(feature = "own-key")]
    fn start_call(&self, run: &mut Running, id: u64, call: &mut Call, frame: &Value) -> Result<(), Reply> {
        let end = |e: SendError| Reply::Failed(e, false);
        let body = frame.get("body").ok_or(end(SendError::ReplyFailed))?;
        let (Some(started), Some(vault)) = (call.key.clone(), self.vault.as_ref()) else { return Err(end(SendError::ReplyFailed)) };
        if call.used {
            return Err(end(SendError::ReplyFailed));
        }
        call.used = true;
        // Read again: a key removed or replaced since the turn began sends nothing.
        let stored = match vault.get() {
            Ok(Some(k)) if k.same_route(&started) => k,
            _ => return Err(end(SendError::KeyUnavailable)),
        };
        match own_key::checked_body(&stored, body) {
            Ok(checked) => {
                let (tx, cancel) = (run.tx.clone(), call.cancel.clone());
                call.open = true;
                std::thread::spawn(move || own_key::send(&stored, &checked, &cancel, &mut |ev| tx.send(Msg::Call(id, ev)).is_ok()));
            }
            Err(_) => {
                // Nothing is sent. The process is told the call failed, and says so itself; the turn ends as NotAllowed.
                call.failure = Some(SendError::NotAllowed);
                for ev in [CallEv::Status(0), CallEv::Failed] {
                    if !matches!(self.write_line(run, &ev.frame(id)), Wrote::Yes) {
                        return Err(end(SendError::Unreachable));
                    }
                }
            }
        }
        Ok(())
    }

    /// One step of the call, passed on to the process as a frame.
    #[cfg(feature = "own-key")]
    fn relay(&self, run: &mut Running, id: u64, call: &mut Call, ev: CallEv) -> Option<Reply> {
        let Some(key) = call.key.clone() else { return None };
        let mut ev = ev;
        match &ev {
            CallEv::Status(n) => {
                call.failure = match n {
                    200 => None,
                    401 | 403 => Some(SendError::KeyRefused),
                    0 => Some(SendError::ProviderUnreachable),
                    _ => None,
                };
            }
            // A reply that holds the key is not passed on, and the turn is not trusted.
            CallEv::Data(d) if key.is_in(d) => {
                call.failure = Some(SendError::ReplyFailed);
                call.dead = true;
                call.cancel.store(true, Ordering::SeqCst);
                ev = CallEv::Failed;
            }
            CallEv::End | CallEv::Failed => call.open = false,
            CallEv::Data(_) => {}
        }
        if matches!(ev, CallEv::Failed) {
            call.open = false;
        }
        match self.write_line(run, &ev.frame(id)) {
            Wrote::Yes => None,
            _ => Some(Reply::Failed(SendError::Unreachable, false)),
        }
    }
}

/// The state of one turn's call to the provider.
struct Call {
    /// The key the turn started with, if it had one.
    #[cfg(feature = "own-key")]
    key: Option<Arc<OwnKey>>,
    #[cfg(feature = "own-key")]
    used: bool,
    #[cfg(feature = "own-key")]
    cancel: Arc<AtomicBool>,
    /// Waiting for the provider: the wait is longer than for the process alone.
    open: bool,
    /// The turn gave up on the call: its later steps are ignored.
    #[cfg(feature = "own-key")]
    dead: bool,
    /// Why the call failed, when this side knows. The process only says `route_failed`.
    failure: Option<SendError>,
}

impl Call {
    fn new(_key: TurnKey) -> Call {
        Call {
            #[cfg(feature = "own-key")]
            key: _key,
            #[cfg(feature = "own-key")]
            used: false,
            #[cfg(feature = "own-key")]
            cancel: Arc::new(AtomicBool::new(false)),
            open: false,
            #[cfg(feature = "own-key")]
            dead: false,
            failure: None,
        }
    }

    /// True when `text` holds the key the turn is using.
    fn echoes(&self, _text: &str) -> bool {
        #[cfg(feature = "own-key")]
        if let Some(k) = &self.key {
            return k.is_in(_text);
        }
        false
    }
}

#[cfg(feature = "own-key")]
impl Drop for Call {
    /// A call still reading when the turn ends is told to stop.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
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

impl StdioService {
    /// The request's params, and the key the turn will use. Only the vault adds a `route`: one that came with the
    /// body is dropped. A keychain error ends the turn instead of falling back to the mock.
    #[cfg(feature = "own-key")]
    fn params_for(&self, body: &Value) -> Result<(Value, TurnKey), SendError> {
        let mut params = body.clone();
        if let Some(o) = params.as_object_mut() {
            o.remove("route");
        }
        let Some(vault) = &self.vault else { return Ok((params, None)) };
        match vault.get().map_err(|_| SendError::KeyUnavailable)? {
            None => Ok((params, None)),
            Some(k) => {
                if let Some(o) = params.as_object_mut() {
                    o.insert("route".into(), k.route());
                }
                Ok((params, Some(k)))
            }
        }
    }

    #[cfg(not(feature = "own-key"))]
    fn params_for(&self, body: &Value) -> Result<(Value, TurnKey), SendError> {
        Ok((body.clone(), ()))
    }
}

impl Service for StdioService {
    fn chat(&self, body: &Value, on_text: &mut dyn FnMut(&str)) -> Result<Option<Proposal>, SendError> {
        let (params, key) = self.params_for(body)?;
        let mut state = self.state.lock().map_err(|_| SendError::Unreachable)?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let line = json!({ "id": id, "method": "chat", "params": params }).to_string();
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
            match self.read_reply(run, id, key.clone(), on_text) {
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
