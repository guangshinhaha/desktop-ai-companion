//! The shell relay for Google requests (#268, decision 0017 section 5.3). The background process builds a
//! request; only the shell checks it against a fixed allowlist, adds the access token and sends it. Prototype
//! build only, and not compiled into a `no-keychain` build (section 5.5).
//!
//! Nothing a caller sends is forwarded as it came. The caller's path is checked as raw text before anything
//! parses it (a URL parser would remove `..` first, and the check would then pass what the caller meant),
//! the URL is built here from a fixed host and the checked segments, and the body is serialised again from the
//! checked fields. The caller sets no header. A refusal says which part was refused, never its value.

use serde_json::Value;

/// The three hosts a request may name. `oauth2.googleapis.com` is not one of them: sign-in, refresh and
/// revoke are the shell's own calls and a caller cannot ask for them.
pub const GMAIL_HOST: &str = "gmail.googleapis.com";
pub const CALENDAR_HOST: &str = "www.googleapis.com";
pub const TASKS_HOST: &str = "tasks.googleapis.com";

/// Longest values accepted anywhere in a request.
const MAX_PATH: usize = 512;
const MAX_ID: usize = 128;
const MAX_QUERY_VALUE: usize = 512;
const MAX_QUERY_PAIRS: usize = 12;
const MAX_TITLE: usize = 1024;
const MAX_NOTES: usize = 8192;
const MAX_DUE: usize = 64;

/// What the background process sends, after it has been read from its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub connection: String,
    pub method: String,
    pub host: String,
    /// No leading slash: `tasks/v1/users/@me/lists`.
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: Option<Value>,
}

/// Which part of a request was refused. Words only: never the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not a request of the expected shape, or it carries a field this relay does not read (a header, say).
    Shape,
    Connection,
    Method,
    Host,
    Path,
    Query,
    Body,
}

impl Refused {
    /// The word the background process reads.
    pub fn kind(self) -> &'static str {
        match self {
            Refused::Shape => "shape",
            Refused::Connection => "connection",
            Refused::Method => "method",
            Refused::Host => "host",
            Refused::Path => "path",
            Refused::Query => "query",
            Refused::Body => "body",
        }
    }
}

impl Request {
    /// Reads one request. Exactly these keys and no others: `connection`, `method`, `host`, `path`, and
    /// optionally `query` (a list of `[key, value]` pairs) and `body`. A `headers` key is refused, not ignored.
    pub fn from_json(v: &Value) -> Result<Request, Refused> {
        let o = v.as_object().ok_or(Refused::Shape)?;
        if o.keys().any(|k| !matches!(k.as_str(), "connection" | "method" | "host" | "path" | "query" | "body")) {
            return Err(Refused::Shape);
        }
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string).ok_or(Refused::Shape);
        let mut query = Vec::new();
        match o.get("query") {
            None | Some(Value::Null) => {}
            Some(Value::Array(pairs)) => {
                for p in pairs {
                    match p.as_array().map(Vec::as_slice) {
                        Some([Value::String(k), Value::String(val)]) => query.push((k.clone(), val.clone())),
                        _ => return Err(Refused::Shape),
                    }
                }
            }
            Some(_) => return Err(Refused::Shape),
        }
        Ok(Request {
            connection: text("connection")?,
            method: text("method")?,
            host: text("host")?,
            path: text("path")?,
            query,
            body: o.get("body").filter(|b| !b.is_null()).cloned(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

/// A request that passed. It is the only thing the sender accepts, so a refused request has nothing to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub connection: String,
    pub method: Method,
    pub host: &'static str,
    /// Checked segments joined with `/`, no leading slash.
    pub path: String,
    pub query: Vec<(String, String)>,
    /// The body serialised again from the checked fields.
    pub body: Option<String>,
    /// For a Tasks delete: the list and task it names, which a one-use approval must match.
    pub delete: Option<(String, String)>,
}

/// Which allowlist row a path matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    GmailCollection,
    GmailOne,
    CalendarEvents,
    CalendarList,
    TaskLists,
    Tasks,
    Task,
}

/// The path as whole segments, or None. Runs on the caller's raw text: ASCII only, no `%` (so no `%2F` and no
/// `%2e%2e`), no backslash, `?` or `#`, no control character, no empty, `.` or `..` segment, no trailing slash.
fn segments(path: &str) -> Option<Vec<&str>> {
    if path.is_empty() || path.len() > MAX_PATH || !path.is_ascii() {
        return None;
    }
    if path.bytes().any(|b| b <= 0x20 || b == 0x7f || matches!(b, b'%' | b'\\' | b'?' | b'#')) {
        return None;
    }
    let segs: Vec<&str> = path.split('/').collect();
    if segs.iter().any(|s| s.is_empty() || *s == "." || *s == "..") {
        return None;
    }
    Some(segs)
}

/// An id Google issues: letters, digits, `-` and `_`.
fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_ID && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Words that are routes on the Tasks API, never a task id.
fn task_id_ok(s: &str) -> bool {
    id_ok(s) && !matches!(s, "clear" | "move" | "batch")
}

fn rule(host: &str, segs: &[&str], linked: Option<&str>) -> Option<(Rule, &'static str)> {
    // A linked id that is not a plain id (`@default`, say) matches nothing.
    let linked = linked.filter(|l| id_ok(l));
    match (host, segs) {
        (GMAIL_HOST, ["gmail", "v1", "users", "me", rest @ ..]) => match rest {
            ["messages" | "threads" | "history" | "profile"] => Some((Rule::GmailCollection, GMAIL_HOST)),
            ["messages" | "threads", id] if id_ok(id) => Some((Rule::GmailOne, GMAIL_HOST)),
            _ => None,
        },
        (CALENDAR_HOST, ["calendar", "v3", rest @ ..]) => match rest {
            ["calendars", "primary", "events"] => Some((Rule::CalendarEvents, CALENDAR_HOST)),
            ["users", "me", "calendarList"] => Some((Rule::CalendarList, CALENDAR_HOST)),
            _ => None,
        },
        (TASKS_HOST, ["tasks", "v1", rest @ ..]) => match rest {
            ["users", "@me", "lists"] => Some((Rule::TaskLists, TASKS_HOST)),
            // The list is the one the shell linked, never one the caller names.
            ["lists", list, "tasks"] if Some(*list) == linked => Some((Rule::Tasks, TASKS_HOST)),
            ["lists", list, "tasks", id] if Some(*list) == linked && task_id_ok(id) => Some((Rule::Task, TASKS_HOST)),
            _ => None,
        },
        _ => None,
    }
}

fn method_of(word: &str) -> Option<Method> {
    match word {
        "GET" => Some(Method::Get),
        "POST" => Some(Method::Post),
        "PATCH" => Some(Method::Patch),
        "DELETE" => Some(Method::Delete),
        _ => None,
    }
}

fn method_allowed(rule: Rule, m: Method) -> bool {
    match rule {
        Rule::GmailCollection | Rule::GmailOne | Rule::CalendarEvents | Rule::CalendarList | Rule::TaskLists => m == Method::Get,
        Rule::Tasks => matches!(m, Method::Get | Method::Post),
        Rule::Task => matches!(m, Method::Get | Method::Patch | Method::Delete),
    }
}

/// The query keys one rule accepts, on a GET. A write carries no query at all.
fn query_keys(rule: Rule) -> &'static [&'static str] {
    match rule {
        Rule::GmailCollection | Rule::GmailOne => &["q", "pageToken", "maxResults", "startHistoryId", "historyTypes", "labelIds", "format"],
        // `fields` narrows what Google sends back (#176): the calendar sync asks only for ids, times, a title
        // and addresses, never a description, a place or a link.
        Rule::CalendarEvents | Rule::CalendarList => &["timeMin", "timeMax", "singleEvents", "orderBy", "pageToken", "maxResults", "fields"],
        Rule::Tasks => &["updatedMin", "showDeleted", "showHidden", "showCompleted", "maxResults", "pageToken"],
        Rule::Task | Rule::TaskLists => &[],
    }
}

fn check_query(rule: Rule, method: Method, query: &[(String, String)]) -> Result<Vec<(String, String)>, Refused> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    if method != Method::Get || query.len() > MAX_QUERY_PAIRS {
        return Err(Refused::Query);
    }
    let allowed = query_keys(rule);
    let mut seen: Vec<&str> = Vec::new();
    for (k, v) in query {
        if !allowed.contains(&k.as_str()) || seen.contains(&k.as_str()) || v.len() > MAX_QUERY_VALUE || v.chars().any(char::is_control) {
            return Err(Refused::Query);
        }
        // `format=raw` returns the whole message, attachments included.
        if k == "format" && !matches!(v.as_str(), "full" | "metadata" | "minimal") {
            return Err(Refused::Query);
        }
        seen.push(k);
    }
    Ok(query.to_vec())
}

/// A task body: an object of only `title`, `notes`, `due` and `status`, every value a string. Any other field
/// (`deleted`, `hidden`, `parent`) is refused. Serialised again, so nothing else can ride along.
fn check_body(method: Method, body: &Option<Value>) -> Result<Option<String>, Refused> {
    match (method, body) {
        (Method::Get | Method::Delete, None) => Ok(None),
        (Method::Get | Method::Delete, Some(_)) => Err(Refused::Body),
        (Method::Post | Method::Patch, Some(Value::Object(o))) if !o.is_empty() => {
            let mut out = serde_json::Map::new();
            for (k, v) in o {
                let s = v.as_str().ok_or(Refused::Body)?;
                let max = match k.as_str() {
                    "title" => MAX_TITLE,
                    "notes" => MAX_NOTES,
                    "due" => MAX_DUE,
                    "status" if matches!(s, "needsAction" | "completed") => MAX_DUE,
                    _ => return Err(Refused::Body),
                };
                if s.len() > max {
                    return Err(Refused::Body);
                }
                out.insert(k.clone(), Value::String(s.to_string()));
            }
            Ok(Some(Value::Object(out).to_string()))
        }
        _ => Err(Refused::Body),
    }
}

/// Checks one request against the allowlist. `linked` is the Tasks list the shell linked for this connection
/// (held by the shell, never taken from a request); with none, no `lists/{id}` path passes.
pub fn check(req: &Request, linked: Option<&str>) -> Result<Checked, Refused> {
    if !crate::store::valid_connection_id(&req.connection) {
        return Err(Refused::Connection);
    }
    let method = method_of(&req.method).ok_or(Refused::Method)?;
    if ![GMAIL_HOST, CALENDAR_HOST, TASKS_HOST].contains(&req.host.as_str()) {
        return Err(Refused::Host);
    }
    let segs = segments(&req.path).ok_or(Refused::Path)?;
    let (rule, host) = rule(&req.host, &segs, linked).ok_or(Refused::Path)?;
    if !method_allowed(rule, method) {
        return Err(Refused::Method);
    }
    let query = check_query(rule, method, &req.query)?;
    let body = check_body(method, &req.body)?;
    // A POST needs a body to create anything; a PATCH with none would be an empty edit.
    if matches!(method, Method::Post | Method::Patch) && body.is_none() {
        return Err(Refused::Body);
    }
    let delete = (method == Method::Delete).then(|| (segs[3].to_string(), segs[5].to_string()));
    Ok(Checked { connection: req.connection.clone(), method, host, path: segs.join("/"), query, body, delete })
}

// ---------------------------------------------------------------- sending

use super::vault::TokenVault;
use super::Endpoints;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most a reply may hold. A longer one is an error, never a cut-off body.
pub const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

/// What goes on the wire: built here from a `Checked` and a token, nowhere else. No `Debug` value: it holds
/// the access token.
pub struct Outgoing {
    pub method: Method,
    pub host: &'static str,
    pub path: String,
    pub query: Vec<(String, String)>,
    /// Every header, set by the shell. Nothing here comes from a caller.
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<String>,
}

impl fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Outgoing(..)")
    }
}

/// A reply with the status and body only. Headers (`Location`, `Set-Cookie`) never come back.
pub struct Incoming {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    Failed,
    TooLarge,
}

/// How a request leaves the shell. Production is `UreqTransport`; tests give a recording fake, so no test
/// request can leave the machine.
pub trait Transport: Send + Sync {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError>;
}

enum Origin {
    Https,
    Loopback(u16),
}

/// HTTPS to the host the check chose, no redirects followed, a size limit on the reply, and the proxy settings
/// the machine has. There is no setting, argument or environment variable that points it elsewhere.
pub struct UreqTransport {
    origin: Origin,
}

impl UreqTransport {
    pub fn https() -> UreqTransport {
        UreqTransport { origin: Origin::Https }
    }

    /// For tests only: plain http to a fake on this machine, whatever host the request named.
    #[doc(hidden)]
    pub fn loopback_for_tests(port: u16) -> UreqTransport {
        UreqTransport { origin: Origin::Loopback(port) }
    }
}

impl Transport for UreqTransport {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError> {
        let mut url = match self.origin {
            Origin::Https => format!("https://{}/{}", out.host, out.path),
            Origin::Loopback(port) => format!("http://127.0.0.1:{port}/{}", out.path),
        };
        if !out.query.is_empty() {
            url.push('?');
            url.push_str(&url::form_urlencoded::Serializer::new(String::new()).extend_pairs(out.query.iter()).finish());
        }
        let agent = super::agent(&url);
        let sent = match out.method {
            Method::Get | Method::Delete => {
                let mut b = if out.method == Method::Get { agent.get(&url) } else { agent.delete(&url) };
                for (k, v) in &out.headers {
                    b = b.header(*k, v.as_str());
                }
                b.call()
            }
            Method::Post | Method::Patch => {
                let mut b = if out.method == Method::Post { agent.post(&url) } else { agent.patch(&url) };
                for (k, v) in &out.headers {
                    b = b.header(*k, v.as_str());
                }
                b.send(out.body.as_deref().unwrap_or("").as_bytes())
            }
        };
        let mut resp = sent.map_err(|_| TransportError::Failed)?;
        let status = resp.status().as_u16();
        match resp.body_mut().with_config().limit(MAX_RESPONSE).read_to_vec() {
            Ok(body) => Ok(Incoming { status, body }),
            Err(ureq::Error::BodyExceedsLimit(_)) => Err(TransportError::TooLarge),
            Err(_) => Err(TransportError::Failed),
        }
    }
}

// ---------------------------------------------------------------- the access token

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    /// No such connection in the vault.
    NotConnected,
    /// Google ended the grant (`invalid_grant`). The user signs in again; the relay does not retry.
    SignInAgain,
    Unavailable,
}

/// Where the access token comes from. The one implementation is `VaultTokens`; a test gives its own.
pub trait TokenSource: Send + Sync {
    fn access_token(&self, connection: &str) -> Result<String, TokenError>;
    /// A reply said the token was refused: forget it, so the next request asks again.
    fn forget(&self, connection: &str);
}

/// Refreshes an access token from the refresh token in the vault and keeps it in this process's memory only,
/// until a minute before it expires. Nothing here is written anywhere.
pub struct VaultTokens {
    vault: Arc<dyn TokenVault + Send + Sync>,
    endpoints: Endpoints,
    cache: Mutex<HashMap<String, (String, Instant)>>,
    /// Connections whose grant Google ended. No refresh is tried for them again.
    dead: Mutex<HashSet<String>>,
}

impl VaultTokens {
    pub fn new(vault: Arc<dyn TokenVault + Send + Sync>, endpoints: Endpoints) -> VaultTokens {
        VaultTokens { vault, endpoints, cache: Mutex::new(HashMap::new()), dead: Mutex::new(HashSet::new()) }
    }
}

impl TokenSource for VaultTokens {
    fn access_token(&self, connection: &str) -> Result<String, TokenError> {
        if self.dead.lock().map_err(|_| TokenError::Unavailable)?.contains(connection) {
            return Err(TokenError::SignInAgain);
        }
        if let Some((token, until)) = self.cache.lock().map_err(|_| TokenError::Unavailable)?.get(connection) {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        let secret = self.vault.get(connection).map_err(|_| TokenError::Unavailable)?.ok_or(TokenError::NotConnected)?;
        let (status, body) = super::post_form(
            &self.endpoints.token,
            &[
                ("client_id", secret.client_id.as_str()),
                ("client_secret", secret.client_secret.as_str()),
                ("refresh_token", secret.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ],
        )
        .ok_or(TokenError::Unavailable)?;
        let reply: Value = serde_json::from_str(&body).map_err(|_| TokenError::Unavailable)?;
        if status == 400 && reply.get("error").and_then(Value::as_str) == Some("invalid_grant") {
            self.dead.lock().map_err(|_| TokenError::Unavailable)?.insert(connection.to_string());
            return Err(TokenError::SignInAgain);
        }
        let token = super::json_str(&reply, "access_token").filter(|_| status == 200).ok_or(TokenError::Unavailable)?;
        let life = reply.get("expires_in").and_then(Value::as_u64).unwrap_or(0).saturating_sub(60).min(3600);
        self.cache.lock().map_err(|_| TokenError::Unavailable)?.insert(connection.to_string(), (token.clone(), Instant::now() + Duration::from_secs(life)));
        Ok(token)
    }

    fn forget(&self, connection: &str) {
        if let Ok(mut c) = self.cache.lock() {
            c.remove(connection);
        }
    }
}

// ---------------------------------------------------------------- the relay

/// Why a request did not get an answer from Google. Words only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Refused(Refused),
    /// The connection is off, paused or unknown (the work-off rule, `Store::may_sync`).
    Off,
    /// A Tasks delete with no one-use approval the shell issued.
    NoApproval,
    Token(TokenError),
    Transport,
    TooLarge,
}

impl Failure {
    pub fn kind(self) -> &'static str {
        match self {
            Failure::Refused(_) => "refused",
            Failure::Off => "off",
            Failure::NoApproval => "no_approval",
            Failure::Token(TokenError::NotConnected) => "not_connected",
            Failure::Token(TokenError::SignInAgain) => "sign_in_again",
            Failure::Token(TokenError::Unavailable) => "token_unavailable",
            Failure::Transport => "transport",
            Failure::TooLarge => "too_large",
        }
    }
}

/// What the background process gets back: a status and a body. No header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// How long a delete approval lasts.
pub const APPROVAL_TTL: Duration = Duration::from_secs(120);
const MAX_APPROVALS: usize = 32;

struct Approval {
    connection: String,
    list: String,
    task: String,
    until: Instant,
}

pub struct Relay {
    transport: Box<dyn Transport>,
    tokens: Box<dyn TokenSource>,
    /// Whether a connection may send now: `Store::may_sync` in the app.
    allowed: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// The Tasks list linked for each connection. Set by the shell, never read from a request.
    linked: Mutex<HashMap<String, String>>,
    approvals: Mutex<Vec<Approval>>,
    approval_ttl: Duration,
    hash_key: Option<HashKey>,
}

impl Relay {
    pub fn new(transport: Box<dyn Transport>, tokens: Box<dyn TokenSource>, allowed: Box<dyn Fn(&str) -> bool + Send + Sync>) -> Relay {
        Relay { transport, tokens, allowed, linked: Mutex::new(HashMap::new()), approvals: Mutex::new(Vec::new()), approval_ttl: APPROVAL_TTL, hash_key: None }
    }

    /// For tests: a shorter approval life.
    #[doc(hidden)]
    pub fn with_approval_ttl(mut self, ttl: Duration) -> Relay {
        self.approval_ttl = ttl;
        self
    }

    /// The key for address hashes. Only the shell holds it.
    pub fn with_hash_key(mut self, key: HashKey) -> Relay {
        self.hash_key = Some(key);
        self
    }

    /// Keyed hashes of addresses, in order. The background process gets these and never an address back.
    /// An entry that is not an address comes back as `None`, so one odd address in a batch costs only itself
    /// (#314 item 4). A missing key or a list that is too long fails the whole call.
    pub fn hash_addresses(&self, addresses: &[String]) -> Result<Vec<Option<String>>, HashError> {
        let key = self.hash_key.as_ref().ok_or(HashError::NoKey)?;
        if addresses.len() > MAX_HASHES {
            return Err(HashError::TooMany);
        }
        Ok(addresses.iter().map(|a| key.hash(a).ok()).collect())
    }

    /// Records the list the user picked for a connection. False for an id that is not a plain id.
    pub fn link_list(&self, connection: &str, list: &str) -> bool {
        if !crate::store::valid_connection_id(connection) || !id_ok(list) {
            return false;
        }
        self.linked.lock().map(|mut l| l.insert(connection.to_string(), list.to_string())).is_ok()
    }

    pub fn unlink_list(&self, connection: &str) {
        if let Ok(mut l) = self.linked.lock() {
            l.remove(connection);
        }
    }

    /// The shell records the user's yes to deleting one task. Not a Tauri command and not a service call: only
    /// shell code that has just shown the approval card calls it (#178). It covers one delete, for 120 seconds.
    pub fn approve_delete(&self, connection: &str, list: &str, task: &str) {
        if !crate::store::valid_connection_id(connection) || !id_ok(list) || !task_id_ok(task) {
            return;
        }
        if let Ok(mut a) = self.approvals.lock() {
            let now = Instant::now();
            a.retain(|x| x.until > now && !(x.connection == connection && x.list == list && x.task == task));
            if a.len() < MAX_APPROVALS {
                a.push(Approval { connection: connection.into(), list: list.into(), task: task.into(), until: now + self.approval_ttl });
            }
        }
    }

    /// Whether a live approval exists for this delete. Uses nothing up.
    fn has_approval(&self, connection: &str, list: &str, task: &str) -> bool {
        let Ok(a) = self.approvals.lock() else { return false };
        let now = Instant::now();
        a.iter().any(|x| x.until > now && x.connection == connection && x.list == list && x.task == task)
    }

    /// Uses up the approval for this delete, if there is a live one.
    fn take_approval(&self, connection: &str, list: &str, task: &str) -> bool {
        let Ok(mut a) = self.approvals.lock() else { return false };
        let now = Instant::now();
        a.retain(|x| x.until > now);
        match a.iter().position(|x| x.connection == connection && x.list == list && x.task == task) {
            Some(i) => {
                a.remove(i);
                true
            }
            None => false,
        }
    }

    /// Checks, then sends. A refused request has no `Checked`, so nothing reaches the transport for it.
    pub fn send(&self, req: &Request) -> Result<Reply, Failure> {
        let linked = self.linked.lock().ok().and_then(|l| l.get(&req.connection).cloned());
        let checked = check(req, linked.as_deref()).map_err(Failure::Refused)?;
        if !(self.allowed)(&checked.connection) {
            return Err(Failure::Off);
        }
        // An unapproved delete is refused before any token is fetched: no call to the token endpoint (#314).
        if let Some((list, task)) = &checked.delete {
            if !self.has_approval(&checked.connection, list, task) {
                return Err(Failure::NoApproval);
            }
        }
        let token = match self.tokens.access_token(&checked.connection) {
            Ok(t) => t,
            Err(e) => {
                // A delete whose token could not be fetched spends its approval: a failed attempt leaves none open.
                if let Some((list, task)) = &checked.delete {
                    self.take_approval(&checked.connection, list, task);
                }
                return Err(Failure::Token(e));
            }
        };
        if let Some((list, task)) = &checked.delete {
            // Used up before the request leaves, so a second delete of the same task is refused.
            if !self.take_approval(&checked.connection, list, task) {
                return Err(Failure::NoApproval);
            }
        }
        let mut headers = vec![("authorization", format!("Bearer {token}")), ("accept", "application/json".to_string())];
        if checked.body.is_some() {
            headers.push(("content-type", "application/json".to_string()));
        }
        let out = Outgoing { method: checked.method, host: checked.host, path: checked.path, query: checked.query, headers, body: checked.body };
        let got = self.transport.send(&out).map_err(|e| match e {
            TransportError::TooLarge => Failure::TooLarge,
            TransportError::Failed => Failure::Transport,
        })?;
        if got.status == 401 {
            self.tokens.forget(&checked.connection);
        }
        let body = String::from_utf8(got.body).map_err(|_| Failure::Transport)?;
        Ok(Reply { status: got.status, body })
    }

    /// One request line from the background process, as JSON, and the answer line. The answer is the status
    /// and body, or one failure word.
    pub fn handle(&self, line: &Value) -> Value {
        // `{"hash": ["ana@example.com", ..]}` asks for keyed address hashes.
        if let Some(list) = line.as_object().filter(|o| o.len() == 1).and_then(|o| o.get("hash")) {
            let addresses: Option<Vec<String>> = list.as_array().and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect());
            return match addresses.ok_or(HashError::Invalid).and_then(|a| self.hash_addresses(&a)) {
                Ok(h) => serde_json::json!({ "ok": true, "hashes": h }),
                Err(e) => serde_json::json!({ "ok": false, "error": "hash", "part": e.kind() }),
            };
        }
        let done = Request::from_json(line).map_err(Failure::Refused).and_then(|r| self.send(&r));
        match done {
            Ok(r) => serde_json::json!({ "ok": true, "status": r.status, "body": r.body }),
            Err(Failure::Refused(why)) => serde_json::json!({ "ok": false, "error": "refused", "part": why.kind() }),
            Err(f) => serde_json::json!({ "ok": false, "error": f.kind() }),
        }
    }
}

// ---------------------------------------------------------------- keyed address hashes

use sha2::{Digest, Sha256};

const MAX_HASHES: usize = 200;

/// HMAC-SHA-256 (RFC 2104) over the `sha2` crate already in the build. No new dependency.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashError {
    NoKey,
    Invalid,
    TooMany,
}

impl HashError {
    pub fn kind(self) -> &'static str {
        match self {
            HashError::NoKey => "no_key",
            HashError::Invalid => "invalid",
            HashError::TooMany => "too_many",
        }
    }
}

/// An address as it is hashed: trimmed and lower-cased, one `@`, no space or control character. Non-ASCII
/// addresses (an internationalised domain, an accented name) are hashed as typed, in lower case; no
/// punycode conversion is made, so the same mailbox written two ways hashes two ways.
fn normalise(address: &str) -> Option<String> {
    let a = address.trim().to_lowercase();
    let (user, domain) = a.split_once('@')?;
    let fine = !user.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && a.len() <= 254
        && a.chars().all(|c| !c.is_whitespace() && !c.is_control());
    fine.then_some(a)
}

/// The key the address hashes use. 32 random bytes the shell makes once and keeps in its own keychain item;
/// no `Debug` value, and no way to read it back out of this type.
pub struct HashKey([u8; 32]);

impl HashKey {
    pub fn from_bytes(bytes: [u8; 32]) -> HashKey {
        HashKey(bytes)
    }

    /// The hex of the keyed hash of one address.
    pub fn hash(&self, address: &str) -> Result<String, HashError> {
        let a = normalise(address).ok_or(HashError::Invalid)?;
        let mut msg = b"companion-address-v1\0".to_vec();
        msg.extend_from_slice(a.as_bytes());
        Ok(super::oauth::hex(&hmac_sha256(&self.0, &msg)))
    }

    /// The key from the keychain, made on first use. Its own service name, apart from the account tokens'
    /// (whose `ids()` the orphan sweep walks) and the store key's.
    pub fn from_keychain() -> Result<HashKey, HashError> {
        HashKey::from_keychain_service(HASH_SERVICE)
    }

    /// As `from_keychain`, under a service name of the caller's choosing: tests use a throwaway one.
    pub fn from_keychain_service(service: &str) -> Result<HashKey, HashError> {
        use security_framework::passwords::{get_generic_password, set_generic_password};
        match get_generic_password(service, "key") {
            Ok(bytes) => <[u8; 32]>::try_from(bytes.as_slice()).map(HashKey).map_err(|_| HashError::NoKey),
            Err(e) if e.code() == -25300 => {
                let fresh = super::oauth::random_bytes(32).map_err(|_| HashError::NoKey)?;
                set_generic_password(service, "key", &fresh).map_err(|_| HashError::NoKey)?;
                <[u8; 32]>::try_from(fresh.as_slice()).map(HashKey).map_err(|_| HashError::NoKey)
            }
            Err(_) => Err(HashError::NoKey),
        }
    }
}

/// The keychain service for the address-hash key in the prototype build.
pub const HASH_SERVICE: &str = "sg.gov.grl.companion.prototype.address-hash";
