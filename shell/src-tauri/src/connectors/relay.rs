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
        Rule::CalendarEvents | Rule::CalendarList => &["timeMin", "timeMax", "singleEvents", "orderBy", "pageToken", "maxResults"],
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
