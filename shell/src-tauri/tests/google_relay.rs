//! The shell relay for Google requests (#268, decision 0017 section 5). Prototype build only. Made-up
//! connections, tokens and addresses; the "provider" is a recording fake or a server on 127.0.0.1. Nothing here
//! reaches the real network, and no account is real.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::connectors::relay::{
    check, hmac_sha256, Checked, Failure, HashError, HashKey, Incoming, Method, Outgoing, Refused, Relay, Reply, Request, TokenError, TokenSource, Transport, TransportError, UreqTransport, VaultTokens, MAX_RESPONSE,
};
use companion_shell::connectors::vault::{MemoryVault, Secret, TokenVault};
use companion_shell::connectors::Endpoints;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CONN: &str = "c0123456789abcdef0123456789abcdef";
const LIST: &str = "MTIzNDU2Nzg5MA";
const TASK: &str = "dGFzazEyMw";

fn req(method: &str, host: &str, path: &str) -> Request {
    Request { connection: CONN.into(), method: method.into(), host: host.into(), path: path.into(), query: vec![], body: None }
}
fn with_body(mut r: Request, body: Value) -> Request {
    r.body = Some(body);
    r
}
fn with_query(mut r: Request, q: &[(&str, &str)]) -> Request {
    r.query = q.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    r
}
fn tasks(method: &str, path: &str) -> Request {
    req(method, "tasks.googleapis.com", path)
}
fn ok(r: &Request) -> Checked {
    check(r, Some(LIST)).unwrap_or_else(|e| panic!("{} {} refused as {:?}", r.method, r.path, e))
}
fn refused(r: &Request) -> Refused {
    check(r, Some(LIST)).expect_err(&format!("{} {} {}", r.method, r.host, r.path))
}

// ---------------------------------------------------------------- what passes

#[test]
fn the_listed_requests_pass() {
    let list_path = format!("tasks/v1/lists/{LIST}/tasks");
    let one_path = format!("tasks/v1/lists/{LIST}/tasks/{TASK}");
    for r in [
        req("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages"),
        req("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages/18c0ffee12"),
        req("GET", "gmail.googleapis.com", "gmail/v1/users/me/threads"),
        req("GET", "gmail.googleapis.com", "gmail/v1/users/me/threads/18c0ffee12"),
        req("GET", "gmail.googleapis.com", "gmail/v1/users/me/history"),
        req("GET", "gmail.googleapis.com", "gmail/v1/users/me/profile"),
        req("GET", "www.googleapis.com", "calendar/v3/calendars/primary/events"),
        req("GET", "www.googleapis.com", "calendar/v3/users/me/calendarList"),
        tasks("GET", "tasks/v1/users/@me/lists"),
        tasks("GET", &list_path),
        with_body(tasks("POST", &list_path), json!({"title": "Buy stamps", "notes": "made up", "due": "2026-12-20T00:00:00.000Z"})),
        tasks("GET", &one_path),
        with_body(tasks("PATCH", &one_path), json!({"status": "completed"})),
        tasks("DELETE", &one_path),
    ] {
        ok(&r);
    }
}

#[test]
fn a_passed_request_is_rebuilt_from_what_was_checked() {
    let r = with_query(req("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages"), &[("q", "from:ana is:unread"), ("format", "metadata")]);
    let c = ok(&r);
    assert_eq!(c.method, Method::Get);
    assert_eq!(c.host, "gmail.googleapis.com");
    assert_eq!(c.path, "gmail/v1/users/me/messages");
    assert_eq!(c.query.len(), 2);
    // The body is the checked fields serialised again, so a key the caller ordered or padded is not kept.
    let b = ok(&with_body(tasks("POST", &format!("tasks/v1/lists/{LIST}/tasks")), json!({"title": "A", "status": "needsAction"})));
    let again: Value = serde_json::from_str(b.body.as_deref().unwrap()).unwrap();
    assert_eq!(again, json!({"title": "A", "status": "needsAction"}));
}

// ---------------------------------------------------------------- method

#[test]
fn every_method_not_listed_is_refused_including_put() {
    let one = format!("tasks/v1/lists/{LIST}/tasks/{TASK}");
    // tasks.update: a PUT that sets deleted:true.
    assert_eq!(refused(&with_body(tasks("PUT", &one), json!({"deleted": true}))), Refused::Method);
    for m in ["PUT", "put", "patch", "Get", "HEAD", "OPTIONS", "TRACE", "CONNECT", "", "GET ", "POST\r\nX: y", "PATCH,DELETE"] {
        assert_eq!(refused(&tasks(m, &one)), Refused::Method, "method {m:?}");
    }
    // A method the path's rule does not list.
    assert_eq!(refused(&req("POST", "gmail.googleapis.com", "gmail/v1/users/me/messages")), Refused::Method);
    assert_eq!(refused(&req("DELETE", "gmail.googleapis.com", "gmail/v1/users/me/messages/abc")), Refused::Method);
    assert_eq!(refused(&req("PATCH", "www.googleapis.com", "calendar/v3/calendars/primary/events")), Refused::Method);
    assert_eq!(refused(&tasks("POST", &one)), Refused::Method);
    assert_eq!(refused(&tasks("DELETE", &format!("tasks/v1/lists/{LIST}/tasks"))), Refused::Method);
    assert_eq!(refused(&tasks("POST", "tasks/v1/users/@me/lists")), Refused::Method);
    assert_eq!(refused(&tasks("PATCH", &format!("tasks/v1/lists/{LIST}/tasks"))), Refused::Method);
}

// ---------------------------------------------------------------- host and path

#[test]
fn paths_not_listed_are_refused() {
    let l = LIST;
    let cases: Vec<(&str, &str, String, Value)> = vec![
        // DELETE users/@me/lists/{linked}: deletes a whole list.
        ("DELETE", "tasks.googleapis.com", format!("tasks/v1/users/@me/lists/{l}"), Value::Null),
        ("GET", "tasks.googleapis.com", format!("tasks/v1/users/@me/lists/{l}"), Value::Null),
        ("PATCH", "tasks.googleapis.com", format!("tasks/v1/users/@me/lists/{l}"), json!({"title": "x"})),
        ("POST", "tasks.googleapis.com", "tasks/v1/users/@me/lists".to_string(), json!({"title": "x"})),
        ("POST", "tasks.googleapis.com", format!("tasks/v1/lists/{l}/clear"), Value::Null),
        ("POST", "tasks.googleapis.com", format!("tasks/v1/lists/{l}/tasks/clear"), Value::Null),
        ("PATCH", "tasks.googleapis.com", format!("tasks/v1/lists/{l}/tasks/clear"), json!({"title": "x"})),
        ("POST", "tasks.googleapis.com", format!("tasks/v1/lists/{l}/tasks/{TASK}/move"), Value::Null),
        ("POST", "tasks.googleapis.com", format!("tasks/v1/lists/{l}/tasks/move"), Value::Null),
        ("PATCH", "tasks.googleapis.com", format!("tasks/v1/lists/{l}/tasks/{TASK}"), json!({"deleted": true})),
        // Both batch endpoints.
        ("POST", "tasks.googleapis.com", "batch".to_string(), Value::Null),
        ("POST", "tasks.googleapis.com", "batch/tasks/v1".to_string(), Value::Null),
        ("POST", "www.googleapis.com", "batch/tasks/v1".to_string(), Value::Null),
        ("POST", "www.googleapis.com", "batch".to_string(), Value::Null),
        // The older Tasks address on the shared host.
        ("GET", "www.googleapis.com", "tasks/v1/users/@me/lists".to_string(), Value::Null),
        ("GET", "www.googleapis.com", format!("tasks/v1/lists/{l}/tasks"), Value::Null),
        ("DELETE", "www.googleapis.com", format!("tasks/v1/lists/{l}/tasks/{TASK}"), Value::Null),
        // Gmail: attachments are never fetched, and no other part of the API passes.
        ("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages/abc/attachments/def".to_string(), Value::Null),
        ("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages/abc/modify".to_string(), Value::Null),
        ("GET", "gmail.googleapis.com", "gmail/v1/users/me/drafts".to_string(), Value::Null),
        ("GET", "gmail.googleapis.com", "gmail/v1/users/me/labels".to_string(), Value::Null),
        ("GET", "gmail.googleapis.com", "gmail/v1/users/someone/messages".to_string(), Value::Null),
        ("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages/abc/".to_string(), Value::Null),
        ("GET", "gmail.googleapis.com", "upload/gmail/v1/users/me/messages".to_string(), Value::Null),
        // Calendar: only the primary calendar's events and the calendar list.
        ("GET", "www.googleapis.com", "calendar/v3/calendars/someone@example.com/events".to_string(), Value::Null),
        ("GET", "www.googleapis.com", "calendar/v3/calendars/primary".to_string(), Value::Null),
        ("GET", "www.googleapis.com", "calendar/v3/calendars/primary/events/abc".to_string(), Value::Null),
        ("GET", "www.googleapis.com", "calendar/v3/calendars/primary/acl".to_string(), Value::Null),
        ("GET", "www.googleapis.com", "drive/v3/files".to_string(), Value::Null),
        ("GET", "www.googleapis.com", "oauth2/v2/userinfo".to_string(), Value::Null),
    ];
    for (m, h, p, b) in cases {
        let mut r = req(m, h, &p);
        if !b.is_null() {
            r.body = Some(b);
        }
        let got = check(&r, Some(LIST));
        assert!(got.is_err(), "{m} {h} {p} must be refused");
    }
}

#[test]
fn other_hosts_are_refused_and_oauth_cannot_be_asked_for() {
    for h in [
        "oauth2.googleapis.com",
        "accounts.google.com",
        "openidconnect.googleapis.com",
        "evil.example",
        "gmail.googleapis.com.evil.example",
        "Gmail.googleapis.com",
        "gmail.googleapis.com:443",
        "gmail.googleapis.com/",
        "gmail.googleapis.com@evil.example",
        "127.0.0.1",
        "",
    ] {
        assert_eq!(refused(&req("GET", h, "gmail/v1/users/me/profile")), Refused::Host, "host {h:?}");
    }
    assert_eq!(refused(&req("POST", "oauth2.googleapis.com", "token")), Refused::Host);
    assert_eq!(refused(&req("POST", "oauth2.googleapis.com", "revoke")), Refused::Host);
}

#[test]
fn dot_segments_and_encoded_slashes_are_refused_before_any_parsing() {
    let l = LIST;
    for p in [
        format!("tasks/v1/lists/{l}/tasks/../../users/@me/lists"),
        format!("tasks/v1/lists/{l}/tasks/.."),
        format!("tasks/v1/lists/{l}/tasks/."),
        "tasks/v1/lists/../users/@me/lists".to_string(),
        format!("tasks/v1/lists/{l}%2Ftasks"),
        format!("tasks/v1/lists/{l}%2ftasks"),
        format!("tasks/v1/lists/{l}/tasks/%2e%2e"),
        format!("tasks/v1/lists/{l}/tasks/%2E%2E/x"),
        "tasks/v1/users/@me/lists%00".to_string(),
        "tasks/v1/users/%40me/lists".to_string(),
        format!("tasks/v1/lists/{l}\\tasks"),
        format!("tasks/v1/lists/{l}/tasks?alt=media"),
        format!("tasks/v1/lists/{l}/tasks#x"),
        format!("tasks/v1/lists/{l}/tasks\n"),
        format!("tasks/v1/lists/{l}/tasks "),
        format!("tasks/v1/lists/{l}/tasks;x"),
        format!("tasks/v1/lists/{l}//tasks"),
        format!("tasks/v1/lists/{l}/tasks/"),
        format!("/tasks/v1/lists/{l}/tasks"),
        format!("tasks/v1/lists/{l}/tasks/\u{ff0e}\u{ff0e}"),
        format!("tasks/v1/lists/{l}/tasks/caf\u{e9}"),
        String::new(),
        "x".repeat(600),
    ] {
        assert_eq!(refused(&tasks("GET", &p)), Refused::Path, "path {p:?}");
    }
    // A POST reaches the same check.
    assert_eq!(refused(&with_body(tasks("POST", &format!("tasks/v1/lists/{l}/tasks/../clear")), json!({"title": "x"}))), Refused::Path);
}

#[test]
fn a_tasks_list_is_the_one_the_shell_linked_never_one_the_caller_names() {
    let other = "b3RoZXI";
    let path = format!("tasks/v1/lists/{other}/tasks");
    assert_eq!(check(&tasks("GET", &path), Some(LIST)), Err(Refused::Path));
    // Before a list is linked, only the list picker's collection passes.
    assert_eq!(check(&tasks("GET", &format!("tasks/v1/lists/{LIST}/tasks")), None), Err(Refused::Path));
    assert!(check(&tasks("GET", "tasks/v1/users/@me/lists"), None).is_ok());
    // A linked id that is not an id never matches anything odd.
    assert_eq!(check(&tasks("GET", "tasks/v1/lists/@default/tasks"), Some("@default")), Err(Refused::Path));
}

#[test]
fn the_connection_must_be_a_connection_id() {
    for c in ["", "c1", "ana@example.com", "C0123456789abcdef0123456789abcdef", "c0123456789abcdef0123456789abcdeg", &format!("{CONN}x")] {
        let mut r = tasks("GET", "tasks/v1/users/@me/lists");
        r.connection = c.into();
        assert_eq!(check(&r, Some(LIST)), Err(Refused::Connection), "connection {c:?}");
    }
}

// ---------------------------------------------------------------- query

#[test]
fn only_listed_query_keys_pass() {
    let gm = req("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages");
    for k in ["access_token", "key", "alt", "uploadType", "parent", "previous", "fields", "prettyPrint", "userIp", "quotaUser", "$.xgafv", "callback", "Q", "q ", "oauth_token", "includeSpamTrash"] {
        assert_eq!(refused(&with_query(gm.clone(), &[(k, "x")])), Refused::Query, "key {k:?}");
    }
    // A key that belongs to another rule.
    assert_eq!(refused(&with_query(gm.clone(), &[("timeMin", "x")])), Refused::Query);
    assert_eq!(refused(&with_query(tasks("GET", &format!("tasks/v1/lists/{LIST}/tasks")), &[("q", "x")])), Refused::Query);
    // A repeated key, an oversized value and a control character.
    assert_eq!(refused(&with_query(gm.clone(), &[("q", "a"), ("q", "b")])), Refused::Query);
    assert_eq!(refused(&with_query(gm.clone(), &[("q", &"x".repeat(600))])), Refused::Query);
    assert_eq!(refused(&with_query(gm.clone(), &[("q", "a\r\nX-HTTP-Method-Override: DELETE")])), Refused::Query);
    // No query on a write, and none on a single task.
    let p = format!("tasks/v1/lists/{LIST}/tasks");
    assert_eq!(refused(&with_query(with_body(tasks("POST", &p), json!({"title": "x"})), &[("maxResults", "1")])), Refused::Query);
    assert_eq!(refused(&with_query(tasks("GET", &format!("{p}/{TASK}")), &[("maxResults", "1")])), Refused::Query);
    assert_eq!(refused(&with_query(tasks("GET", "tasks/v1/users/@me/lists"), &[("maxResults", "1")])), Refused::Query);
    // The listed keys pass.
    ok(&with_query(tasks("GET", &p), &[("updatedMin", "2026-12-01T00:00:00Z"), ("showDeleted", "true"), ("showHidden", "true"), ("showCompleted", "true"), ("maxResults", "50"), ("pageToken", "t")]));
    ok(&with_query(gm.clone(), &[("q", "x"), ("pageToken", "t"), ("maxResults", "5"), ("startHistoryId", "1"), ("historyTypes", "messageAdded"), ("labelIds", "INBOX"), ("format", "full")]));
    ok(&with_query(req("GET", "www.googleapis.com", "calendar/v3/calendars/primary/events"), &[("timeMin", "a"), ("timeMax", "b"), ("singleEvents", "true"), ("orderBy", "startTime"), ("pageToken", "t"), ("maxResults", "5")]));
}

#[test]
fn gmail_format_raw_is_refused_because_it_returns_attachments() {
    let one = req("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages/abc");
    for f in ["raw", "RAW", "", "full,raw", "metadata "] {
        assert_eq!(refused(&with_query(one.clone(), &[("format", f)])), Refused::Query, "format {f:?}");
    }
    for f in ["full", "metadata", "minimal"] {
        ok(&with_query(one.clone(), &[("format", f)]));
    }
}

// ---------------------------------------------------------------- body

#[test]
fn a_write_body_carries_only_the_four_fields() {
    let l = format!("tasks/v1/lists/{LIST}/tasks");
    let one = format!("{l}/{TASK}");
    for b in [
        json!({"deleted": true}),
        json!({"title": "x", "deleted": true}),
        json!({"hidden": true}),
        json!({"title": "x", "parent": "p"}),
        json!({"title": "x", "id": "y"}),
        json!({"title": "x", "links": []}),
        json!({"title": 5}),
        json!({"title": null}),
        json!({"title": ["a"]}),
        json!({"status": "deleted"}),
        json!({"status": "COMPLETED"}),
        json!({"status": true}),
        json!({}),
        json!([]),
        json!("title"),
        json!(null),
        json!({"title": "x".repeat(2000)}),
        json!({"notes": "x".repeat(9000)}),
    ] {
        for r in [tasks("POST", &l), tasks("PATCH", &one)] {
            let r = if b.is_null() { r } else { with_body(r, b.clone()) };
            assert_eq!(refused(&r), Refused::Body, "{} {b}", r.method);
        }
    }
    // A write with no body, and a read or delete with one.
    assert_eq!(refused(&tasks("POST", &l)), Refused::Body);
    assert_eq!(refused(&tasks("PATCH", &one)), Refused::Body);
    assert_eq!(refused(&with_body(tasks("GET", &one), json!({"title": "x"}))), Refused::Body);
    assert_eq!(refused(&with_body(tasks("DELETE", &one), json!({"title": "x"}))), Refused::Body);
    assert_eq!(refused(&with_body(req("GET", "gmail.googleapis.com", "gmail/v1/users/me/profile"), json!({}))), Refused::Body);
}

// ---------------------------------------------------------------- the request line

#[test]
fn a_request_with_a_field_this_relay_does_not_read_is_refused_not_ignored() {
    let good = json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists"});
    assert!(Request::from_json(&good).is_ok());
    // No header comes from the caller: not X-HTTP-Method-Override, not authorization.
    for extra in ["headers", "header", "token", "access_token", "url", "origin", "redirect", "Authorization"] {
        let mut v = good.clone();
        v[extra] = json!({"X-HTTP-Method-Override": "DELETE"});
        assert_eq!(Request::from_json(&v), Err(Refused::Shape), "key {extra:?}");
    }
    for bad in [json!([]), json!("x"), json!(null), json!({"connection": CONN}), json!({"connection": 1, "method": "GET", "host": "h", "path": "p"})] {
        assert_eq!(Request::from_json(&bad), Err(Refused::Shape));
    }
    let mut v = good.clone();
    v["query"] = json!([["maxResults", 5]]);
    assert_eq!(Request::from_json(&v), Err(Refused::Shape));
    v["query"] = json!({"maxResults": "5"});
    assert_eq!(Request::from_json(&v), Err(Refused::Shape));
    v["query"] = json!([["maxResults", "5"]]);
    assert_eq!(Request::from_json(&v).unwrap().query, vec![("maxResults".to_string(), "5".to_string())]);
}

// ---------------------------------------------------------------- the relay with a recording fake

const ACCESS: &str = "MARKER-ACCESS-7f3a";
const REFRESH: &str = "MARKER-REFRESH-2c9d";

#[derive(Clone, Debug)]
struct Seen {
    method: Method,
    host: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Option<String>,
}

/// Records every request that reaches it. A refused request must leave this empty.
#[derive(Clone, Default)]
struct Recorder {
    seen: Arc<Mutex<Vec<Seen>>>,
    reply: Arc<Mutex<Option<Result<(u16, Vec<u8>), TransportError>>>>,
}

impl Transport for Recorder {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError> {
        self.seen.lock().unwrap().push(Seen {
            method: out.method,
            host: out.host.to_string(),
            path: out.path.clone(),
            query: out.query.clone(),
            headers: out.headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            body: out.body.clone(),
        });
        match self.reply.lock().unwrap().clone() {
            Some(Ok((status, body))) => Ok(Incoming { status, body }),
            Some(Err(e)) => Err(e),
            None => Ok(Incoming { status: 200, body: b"{\"items\":[]}".to_vec() }),
        }
    }
}

impl Recorder {
    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

struct FixedToken(Mutex<Result<String, TokenError>>, AtomicUsize);
impl TokenSource for FixedToken {
    fn access_token(&self, _: &str) -> Result<String, TokenError> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.lock().unwrap().clone()
    }
    fn forget(&self, _: &str) {}
}
impl FixedToken {
    fn new() -> FixedToken {
        FixedToken(Mutex::new(Ok(ACCESS.to_string())), AtomicUsize::new(0))
    }
}

fn relay_with(rec: &Recorder, on: bool) -> Relay {
    let r = Relay::new(Box::new(rec.clone()), Box::new(FixedToken::new()), Box::new(move |_| on));
    assert!(r.link_list(CONN, LIST));
    r
}
fn relay(rec: &Recorder) -> Relay {
    relay_with(rec, true)
}

#[test]
fn a_refused_request_sends_nothing_and_a_listed_one_does() {
    let rec = Recorder::default();
    let r = relay(&rec);
    let one = format!("tasks/v1/lists/{LIST}/tasks/{TASK}");
    // The PUT that sets deleted:true.
    let put = with_body(tasks("PUT", &one), json!({"deleted": true}));
    assert_eq!(r.send(&put), Err(Failure::Refused(Refused::Method)));
    for p in ["tasks/v1/users/@me/lists/".to_string() + LIST, format!("tasks/v1/lists/{LIST}/clear"), format!("tasks/v1/lists/{LIST}/tasks/{TASK}/move"), "batch".into(), "batch/tasks/v1".into(), format!("tasks/v1/lists/{LIST}/tasks/../x")] {
        for m in ["GET", "POST", "PATCH", "DELETE"] {
            assert!(r.send(&with_body(tasks(m, &p), json!({"title": "x"}))).is_err());
        }
    }
    assert!(r.send(&with_body(tasks("PATCH", &one), json!({"deleted": true}))).is_err());
    assert!(r.send(&req("GET", "www.googleapis.com", &format!("tasks/v1/lists/{LIST}/tasks"))).is_err());
    assert_eq!(rec.count(), 0, "a refused request left the shell");
    let got = r.send(&tasks("GET", "tasks/v1/users/@me/lists")).unwrap();
    assert_eq!(got, Reply { status: 200, body: "{\"items\":[]}".into() });
    assert_eq!(rec.count(), 1);
}

#[test]
fn the_shell_sets_every_header_and_the_caller_none() {
    let rec = Recorder::default();
    let r = relay(&rec);
    // A line carrying a header is refused whole.
    let line = json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists", "headers": {"X-HTTP-Method-Override": "DELETE", "Authorization": "Bearer other"}});
    assert_eq!(r.handle(&line), json!({"ok": false, "error": "refused", "part": "shape"}));
    assert_eq!(rec.count(), 0);
    // A listed request: the headers are the shell's.
    r.send(&with_body(tasks("POST", &format!("tasks/v1/lists/{LIST}/tasks")), json!({"title": "x"}))).unwrap();
    let seen = rec.seen.lock().unwrap()[0].clone();
    let names: Vec<&str> = seen.headers.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["authorization", "accept", "content-type"]);
    assert_eq!(seen.headers[0].1, format!("Bearer {ACCESS}"));
    assert!(!names.iter().any(|n| n.to_lowercase().contains("override")));
    assert_eq!(seen.host, "tasks.googleapis.com");
    assert_eq!(seen.method, Method::Post);
    assert_eq!(seen.path, format!("tasks/v1/lists/{LIST}/tasks"));
    assert!(seen.query.is_empty());
    assert_eq!(seen.body.as_deref(), Some("{\"title\":\"x\"}"));
}

#[test]
fn an_off_or_paused_connection_sends_nothing() {
    let rec = Recorder::default();
    let r = relay_with(&rec, false);
    assert_eq!(r.send(&tasks("GET", "tasks/v1/users/@me/lists")), Err(Failure::Off));
    assert_eq!(rec.count(), 0);
}

#[test]
fn the_reply_is_status_and_body_and_a_failure_is_one_word() {
    let rec = Recorder::default();
    let r = relay(&rec);
    *rec.reply.lock().unwrap() = Some(Ok((404, b"{\"error\":\"gone\"}".to_vec())));
    assert_eq!(r.send(&tasks("GET", "tasks/v1/users/@me/lists")).unwrap().status, 404);
    *rec.reply.lock().unwrap() = Some(Err(TransportError::TooLarge));
    assert_eq!(r.handle(&json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists"})), json!({"ok": false, "error": "too_large"}));
    *rec.reply.lock().unwrap() = Some(Err(TransportError::Failed));
    assert_eq!(r.send(&tasks("GET", "tasks/v1/users/@me/lists")), Err(Failure::Transport));
    let ok = {
        *rec.reply.lock().unwrap() = None;
        r.handle(&json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists"}))
    };
    assert_eq!(ok["ok"], true);
    assert_eq!(ok["status"], 200);
}

// ---------------------------------------------------------------- the real transport against a fake on 127.0.0.1

struct Server {
    port: u16,
    hits: Arc<Mutex<Vec<(String, String, Vec<(String, String)>, String)>>>,
    server: Arc<tiny_http::Server>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

/// `/redirect` answers 307 to `/elsewhere`; `/big` answers more than the limit; anything else answers 200 JSON.
fn serve() -> Server {
    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let port = server.server_addr().to_ip().unwrap().port();
    let hits = Arc::new(Mutex::new(Vec::new()));
    let (s, h) = (server.clone(), hits.clone());
    std::thread::spawn(move || {
        for mut req in s.incoming_requests() {
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            let url = req.url().to_string();
            let headers = req.headers().iter().map(|x| (x.field.as_str().as_str().to_lowercase(), x.value.as_str().to_string())).collect();
            h.lock().unwrap().push((req.method().to_string(), url.clone(), headers, body));
            let _ = match url.split('?').next().unwrap_or("") {
                "/redirect" => req.respond(tiny_http::Response::empty(307).with_header(tiny_http::Header::from_bytes("Location", "/elsewhere").unwrap()).with_header(tiny_http::Header::from_bytes("Set-Cookie", "sid=made-up").unwrap())),
                "/big" => req.respond(tiny_http::Response::from_data(vec![b'x'; (MAX_RESPONSE + 10) as usize])),
                "/elsewhere" => req.respond(tiny_http::Response::from_string("elsewhere")),
                _ => req.respond(tiny_http::Response::from_string("{\"ok\":true}")),
            };
        }
    });
    Server { port, hits, server }
}

fn real_relay(srv: &Server) -> Relay {
    let r = Relay::new(Box::new(UreqTransport::loopback_for_tests(srv.port)), Box::new(FixedToken::new()), Box::new(|_| true));
    assert!(r.link_list(CONN, LIST));
    r
}

#[test]
fn the_real_transport_sends_only_the_shells_headers_and_the_checked_url() {
    let srv = serve();
    let r = real_relay(&srv);
    let got = r.send(&with_query(req("GET", "gmail.googleapis.com", "gmail/v1/users/me/messages"), &[("q", "from:ana & x=y"), ("format", "metadata")])).unwrap();
    assert_eq!((got.status, got.body.as_str()), (200, "{\"ok\":true}"));
    let hits = srv.hits.lock().unwrap();
    let (method, url, headers, _) = &hits[0];
    assert_eq!(method, "GET");
    // The query is encoded, so a value cannot add a key of its own.
    let parsed = url::Url::parse(&format!("http://x{url}")).unwrap();
    assert_eq!(parsed.path(), "/gmail/v1/users/me/messages");
    assert_eq!(parsed.query_pairs().count(), 2);
    assert!(headers.iter().any(|(k, v)| k == "authorization" && v == &format!("Bearer {ACCESS}")));
    assert!(!headers.iter().any(|(k, _)| k.contains("override") || k == "cookie"));
}

#[test]
fn a_redirect_is_not_followed_and_none_of_its_headers_come_back() {
    let srv = serve();
    let r = real_relay(&srv);
    // The fake answers 307 on this path. The checked path cannot be `redirect`, so go through the transport.
    let t = UreqTransport::loopback_for_tests(srv.port);
    let out = Outgoing { method: Method::Get, host: "tasks.googleapis.com", path: "redirect".into(), query: vec![], headers: vec![("authorization", format!("Bearer {ACCESS}"))], body: None };
    let got = t.send(&out).unwrap();
    assert_eq!(got.status, 307);
    assert!(got.body.is_empty());
    assert!(srv.hits.lock().unwrap().iter().all(|(_, url, _, _)| url != "/elsewhere"), "the redirect was followed, with the token");
    drop(r);
}

#[test]
fn a_reply_over_the_limit_is_an_error_not_a_cut_off_body() {
    let srv = serve();
    let t = UreqTransport::loopback_for_tests(srv.port);
    let out = Outgoing { method: Method::Get, host: "tasks.googleapis.com", path: "big".into(), query: vec![], headers: vec![], body: None };
    assert!(matches!(t.send(&out), Err(TransportError::TooLarge)));
}

// ---------------------------------------------------------------- the access token

struct TokenServer {
    base: String,
    hits: Arc<Mutex<Vec<Vec<(String, String)>>>>,
    mode: Arc<Mutex<&'static str>>,
    server: Arc<tiny_http::Server>,
}
impl Drop for TokenServer {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn token_server() -> TokenServer {
    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let mode = Arc::new(Mutex::new("ok"));
    let (s, h, m) = (server.clone(), hits.clone(), mode.clone());
    std::thread::spawn(move || {
        for mut req in s.incoming_requests() {
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            h.lock().unwrap().push(url::form_urlencoded::parse(body.as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect());
            let (code, text) = match *m.lock().unwrap() {
                "grant" => (400, format!("{{\"error\":\"invalid_grant\",\"error_description\":\"{REFRESH} {ACCESS}\"}}")),
                "down" => (503, "busy".to_string()),
                _ => (200, format!("{{\"access_token\":\"{ACCESS}\",\"expires_in\":3600,\"token_type\":\"Bearer\"}}")),
            };
            let _ = req.respond(tiny_http::Response::from_string(text).with_status_code(code));
        }
    });
    TokenServer { base, hits, mode, server }
}

fn vault_tokens(ts: &TokenServer) -> (VaultTokens, Arc<MemoryVault>) {
    let vault = Arc::new(MemoryVault::new());
    vault.add(CONN, &Secret { refresh_token: REFRESH.into(), client_id: "made-up-client".into(), client_secret: "made-up-secret".into(), scopes: "openid email".into() }).unwrap();
    let ep = Endpoints { auth: String::new(), token: format!("{}/token", ts.base), userinfo: String::new(), revoke: String::new() };
    (VaultTokens::new(vault.clone(), ep), vault)
}

#[test]
fn the_access_token_is_refreshed_from_the_vault_and_kept_in_memory() {
    let ts = token_server();
    let (tokens, _vault) = vault_tokens(&ts);
    assert_eq!(tokens.access_token(CONN).unwrap(), ACCESS);
    assert_eq!(tokens.access_token(CONN).unwrap(), ACCESS);
    let hits = ts.hits.lock().unwrap();
    assert_eq!(hits.len(), 1, "a second request refreshed again");
    let get = |k: &str| hits[0].iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    assert_eq!(get("grant_type").as_deref(), Some("refresh_token"));
    assert_eq!(get("refresh_token").as_deref(), Some(REFRESH));
    assert_eq!(get("client_id").as_deref(), Some("made-up-client"));
    drop(hits);
    // A refused token is forgotten, so the next request asks again.
    tokens.forget(CONN);
    tokens.access_token(CONN).unwrap();
    assert_eq!(ts.hits.lock().unwrap().len(), 2);
    assert_eq!(tokens.access_token("c00000000000000000000000000000000"), Err(TokenError::NotConnected));
}

#[test]
fn invalid_grant_means_sign_in_again_with_no_retry_loop() {
    let ts = token_server();
    let (tokens, _vault) = vault_tokens(&ts);
    *ts.mode.lock().unwrap() = "grant";
    for _ in 0..4 {
        assert_eq!(tokens.access_token(CONN), Err(TokenError::SignInAgain));
    }
    assert_eq!(ts.hits.lock().unwrap().len(), 1, "the relay kept asking Google after invalid_grant");
    // Through the relay it is one word, with no provider text in it.
    let rec = Recorder::default();
    let relay = Relay::new(Box::new(rec.clone()), Box::new(tokens), Box::new(|_| true));
    let out = relay.handle(&json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists"}));
    assert_eq!(out, json!({"ok": false, "error": "sign_in_again"}));
    assert_eq!(rec.count(), 0);
}

#[test]
fn a_provider_that_is_down_is_unavailable_and_says_nothing_of_the_reply() {
    let ts = token_server();
    let (tokens, _vault) = vault_tokens(&ts);
    *ts.mode.lock().unwrap() = "down";
    assert_eq!(tokens.access_token(CONN), Err(TokenError::Unavailable));
}

// ---------------------------------------------------------------- the one-use delete approval

fn one() -> String {
    format!("tasks/v1/lists/{LIST}/tasks/{TASK}")
}

#[test]
fn a_tasks_delete_needs_a_one_use_approval_and_a_second_use_is_refused() {
    let rec = Recorder::default();
    let r = relay(&rec);
    let del = tasks("DELETE", &one());
    assert_eq!(r.send(&del), Err(Failure::NoApproval));
    assert_eq!(rec.count(), 0);
    r.approve_delete(CONN, LIST, TASK);
    assert_eq!(r.send(&del).unwrap().status, 200);
    assert_eq!(rec.count(), 1);
    assert_eq!(rec.seen.lock().unwrap()[0].method, Method::Delete);
    // The same approval a second time.
    assert_eq!(r.send(&del), Err(Failure::NoApproval));
    assert_eq!(rec.count(), 1);
}

/// Counts every call for an access token, so a test can tell that none was made.
struct CountingToken(Arc<AtomicUsize>);
impl TokenSource for CountingToken {
    fn access_token(&self, _: &str) -> Result<String, TokenError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(ACCESS.to_string())
    }
    fn forget(&self, _: &str) {}
}

#[test]
fn an_unapproved_delete_never_asks_for_a_token() {
    // #314 item 1: the refusal comes before the token fetch, so no refresh token and client secret leave the
    // shell for a request that was never going to be sent.
    let rec = Recorder::default();
    let fetched = Arc::new(AtomicUsize::new(0));
    let r = Relay::new(Box::new(rec.clone()), Box::new(CountingToken(fetched.clone())), Box::new(|_| true));
    assert!(r.link_list(CONN, LIST));
    for _ in 0..3 {
        assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval));
    }
    assert_eq!(fetched.load(Ordering::SeqCst), 0, "no token fetched for a refused delete");
    assert_eq!(rec.count(), 0);
    // An approved one fetches once and sends once.
    r.approve_delete(CONN, LIST, TASK);
    assert_eq!(r.send(&tasks("DELETE", &one())).unwrap().status, 200);
    assert_eq!(fetched.load(Ordering::SeqCst), 1);
    assert_eq!(rec.count(), 1);
}

#[test]
fn an_approval_is_for_one_task_of_one_connection_and_one_list() {
    let rec = Recorder::default();
    let r = relay(&rec);
    r.approve_delete(CONN, LIST, "b3RoZXJ0YXNr");
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval));
    r.approve_delete("c00000000000000000000000000000001", LIST, TASK);
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval));
    r.approve_delete(CONN, "b3RoZXJsaXN0", TASK);
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval));
    // Approving the same task twice is still one use.
    r.approve_delete(CONN, LIST, TASK);
    r.approve_delete(CONN, LIST, TASK);
    assert!(r.send(&tasks("DELETE", &one())).is_ok());
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval));
    assert_eq!(rec.count(), 1);
}

#[test]
fn an_approval_runs_out_and_nothing_a_request_carries_can_make_one() {
    let rec = Recorder::default();
    let r = Relay::new(Box::new(rec.clone()), Box::new(FixedToken::new()), Box::new(|_| true)).with_approval_ttl(Duration::from_millis(30));
    assert!(r.link_list(CONN, LIST));
    r.approve_delete(CONN, LIST, TASK);
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval));
    // A line that names an approval is a refused shape, not an approval.
    let line = json!({"connection": CONN, "method": "DELETE", "host": "tasks.googleapis.com", "path": one(), "approved": true, "approval": "x"});
    assert_eq!(r.handle(&line), json!({"ok": false, "error": "refused", "part": "shape"}));
    // A DELETE with a body, or one that does not name the linked list, never reaches an approval.
    r.approve_delete(CONN, LIST, TASK);
    assert_eq!(r.send(&with_body(tasks("DELETE", &one()), json!({"title": "x"}))), Err(Failure::Refused(Refused::Body)));
    assert_eq!(rec.count(), 0);
    // Still there for the real request.
    assert!(r.send(&tasks("DELETE", &one())).is_ok());
}

// ---------------------------------------------------------------- keyed address hashes

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn hmac_sha256_matches_the_rfc_4231_vectors() {
    // (key, data, expected)
    let cases: Vec<(Vec<u8>, Vec<u8>, &str)> = vec![
        (vec![0x0b; 20], b"Hi There".to_vec(), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"),
        (b"Jefe".to_vec(), b"what do ya want for nothing?".to_vec(), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"),
        (vec![0xaa; 20], vec![0xdd; 50], "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe"),
        ((1u8..=25).collect(), vec![0xcd; 50], "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b"),
        (vec![0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First".to_vec(), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"),
        (
            vec![0xaa; 131],
            b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.".to_vec(),
            "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
        ),
    ];
    for (key, data, want) in cases {
        assert_eq!(hex(&hmac_sha256(&key, &data)), want);
    }
}

#[test]
fn the_shell_hashes_addresses_and_hands_back_only_hashes() {
    let rec = Recorder::default();
    let r = relay(&rec).with_hash_key(HashKey::from_bytes([7u8; 32]));
    let got = r.hash_addresses(&["Ana@Example.com ".into(), "ana@example.com".into(), "ben@example.com".into()]).unwrap();
    let got: Vec<String> = got.into_iter().map(|h| h.expect("a good address hashes")).collect();
    assert_eq!(got[0], got[1], "case and spaces change the hash");
    assert_ne!(got[0], got[2]);
    assert_eq!(got[0].len(), 64);
    assert!(!got.iter().any(|h| h.contains("ana") || h.contains("example")));
    // A different key gives different hashes, so the hash is not a plain digest.
    let other = relay(&rec).with_hash_key(HashKey::from_bytes([8u8; 32]));
    assert_ne!(other.hash_addresses(&["ana@example.com".into()]).unwrap()[0].as_deref(), Some(got[0].as_str()));
    // The line the background process sends, and the answer: hashes only.
    let out = r.handle(&json!({"hash": ["ana@example.com"]}));
    assert_eq!(out, json!({"ok": true, "hashes": [got[0].clone()]}));
    assert!(!out.to_string().contains("example.com"));
}

#[test]
fn a_bad_address_a_missing_key_or_too_many_addresses_hash_nothing() {
    let rec = Recorder::default();
    assert_eq!(relay(&rec).hash_addresses(&["ana@example.com".into()]), Err(HashError::NoKey));
    let r = relay(&rec).with_hash_key(HashKey::from_bytes([7u8; 32]));
    // One address that is not an address costs only its own entry; the rest of the batch still hashes (#314).
    for bad in ["", "ana", "@example.com", "ana@", "a@b@c", "ana @example.com", "ana@exa\nmple.com"] {
        let got = r.hash_addresses(&["ben@example.com".into(), bad.into(), "cy@example.com".into()]).unwrap();
        assert!(got[0].is_some() && got[1].is_none() && got[2].is_some(), "{bad:?}");
    }
    // A non-ASCII address hashes, in lower case, and differs from its ASCII look-alike.
    let uni = r.hash_addresses(&["An\u{e9}@Example.com".into(), "an\u{e9}@example.com".into(), "ane@example.com".into(), "ana@\u{4f8b}\u{3048}.jp".into()]).unwrap();
    assert!(uni.iter().all(Option::is_some));
    assert_eq!(uni[0], uni[1]);
    assert_ne!(uni[1], uni[2]);
    assert_eq!(r.hash_addresses(&vec!["a@b.co".to_string(); 201]), Err(HashError::TooMany));
    assert_eq!(r.handle(&json!({"hash": "ana@example.com"})), json!({"ok": false, "error": "hash", "part": "invalid"}));
    // On the line, a bad entry is a null in its place.
    let out = r.handle(&json!({"hash": ["ana@example.com", "not an address", "\u{4f8b}@\u{4f8b}.jp"]}));
    assert_eq!(out["ok"], json!(true));
    assert!(out["hashes"][0].is_string() && out["hashes"][1].is_null() && out["hashes"][2].is_string());
    assert_eq!(relay(&rec).handle(&json!({"hash": ["ana@example.com"]})), json!({"ok": false, "error": "hash", "part": "no_key"}));
}

// ---------------------------------------------------------------- the token goes nowhere but the request to Google

fn tmp(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-relay-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn the_marker_tokens_appear_only_in_the_request_to_google() {
    use companion_shell::store::{Fixed, Label, Store};
    let dir = tmp("marker");
    let mut store = Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap();
    store.add_connection(CONN, "google", "ana@example.com", Label::Personal, "openid email", 1_000).unwrap();
    let ts = token_server();
    let (tokens, _vault) = vault_tokens(&ts);
    let rec = Recorder::default();
    let allowed = {
        // The gate the app uses is the store's.
        let on = store.may_sync(CONN);
        Box::new(move |_: &str| on)
    };
    let relay = Relay::new(Box::new(rec.clone()), Box::new(tokens), allowed).with_hash_key(HashKey::from_bytes([7u8; 32]));
    assert!(relay.link_list(CONN, LIST));

    // Everything the web view or the background process can be told.
    let mut told: Vec<String> = Vec::new();
    let lines = [
        json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists"}),
        json!({"connection": CONN, "method": "POST", "host": "tasks.googleapis.com", "path": format!("tasks/v1/lists/{LIST}/tasks"), "body": {"title": "made up"}}),
        json!({"connection": CONN, "method": "DELETE", "host": "tasks.googleapis.com", "path": one()}),
        json!({"connection": CONN, "method": "PUT", "host": "tasks.googleapis.com", "path": one(), "body": {"deleted": true}}),
        json!({"connection": CONN, "method": "GET", "host": "oauth2.googleapis.com", "path": "token"}),
        json!({"connection": CONN, "method": "GET", "host": "tasks.googleapis.com", "path": "tasks/v1/users/@me/lists", "headers": {"authorization": "x"}}),
        json!({"hash": ["ana@example.com"]}),
    ];
    for l in &lines {
        told.push(relay.handle(l).to_string());
    }
    *rec.reply.lock().unwrap() = Some(Err(TransportError::Failed));
    told.push(relay.handle(&lines[0]).to_string());
    *ts.mode.lock().unwrap() = "grant";
    // Debug text of what the relay returns, too.
    told.push(format!("{:?}", relay.send(&req("GET", "tasks.googleapis.com", "tasks/v1/users/@me/lists"))));
    told.push(format!("{:?}", Outgoing { method: Method::Get, host: "tasks.googleapis.com", path: "p".into(), query: vec![], headers: vec![("authorization", format!("Bearer {ACCESS}"))], body: None }));
    told.push(format!("{:?}", Secret { refresh_token: REFRESH.into(), client_id: "c".into(), client_secret: "s".into(), scopes: "x".into() }));
    for t in &told {
        assert!(!t.contains(ACCESS) && !t.contains(REFRESH), "a token reached a reply: {t}");
    }

    // The one place the access token goes: the Authorization header to Google.
    let seen = rec.seen.lock().unwrap();
    assert!(seen.iter().any(|s| s.headers.iter().any(|(k, v)| k == "authorization" && v.contains(ACCESS))));
    assert!(seen.iter().all(|s| s.path.is_empty() || !s.path.contains(ACCESS) && s.query.iter().all(|(_, v)| !v.contains(ACCESS))));
    assert!(seen.iter().all(|s| s.body.as_deref().map_or(true, |b| !b.contains(ACCESS) && !b.contains(REFRESH))));
    drop(seen);

    // The store and its audit trail.
    let audit = store.export_audit().unwrap();
    assert!(!audit.contains(ACCESS) && !audit.contains(REFRESH));
    drop(store);
    for e in std::fs::read_dir(&dir).unwrap() {
        let bytes = std::fs::read(e.unwrap().path()).unwrap();
        assert!(!contains(&bytes, ACCESS) && !contains(&bytes, REFRESH), "a token is in the store folder");
    }

    // The background process: started as the shell starts it (nothing from this process's environment), given
    // a chat turn after all of the above, and its stdout and stderr searched.
    let mut child = std::process::Command::new(companion_shell::service::NODE_PATH)
        .arg(companion_shell::service::SCRIPT_PATH)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir("/")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{}", json!({"id": 1, "method": "chat", "params": {"classification": "synthetic", "messages": [{"role": "user", "content": "hi"}]}})).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(!contains(&out.stdout, ACCESS) && !contains(&out.stdout, REFRESH));
    assert!(!contains(&out.stderr, ACCESS) && !contains(&out.stderr, REFRESH));
    assert!(contains(&out.stdout, "mock reply"), "the service did not answer, so the search above proved nothing");
}

/// Real login keychain, so `#[ignore]`d like the vault's. Run on a signed-in Mac:
///   cd shell/src-tauri && cargo test --features prototype --test google_relay -- --ignored hash_key_keychain
#[test]
#[ignore]
fn hash_key_keychain_is_made_once_and_stays_the_same() {
    let service = format!("sg.gov.grl.companion.test.address-hash.{}", std::process::id());
    let a = HashKey::from_keychain_service(&service).unwrap();
    let b = HashKey::from_keychain_service(&service).unwrap();
    assert_eq!(a.hash("ana@example.com").unwrap(), b.hash("ana@example.com").unwrap());
    let _ = security_framework::passwords::delete_generic_password(&service, "key");
}

#[test]
fn a_delete_whose_token_cannot_be_fetched_leaves_no_approval_open() {
    let rec = Recorder::default();
    let token = FixedToken::new();
    *token.0.lock().unwrap() = Err(TokenError::Unavailable);
    let r = Relay::new(Box::new(rec.clone()), Box::new(token), Box::new(|_| true));
    assert!(r.link_list(CONN, LIST));
    r.approve_delete(CONN, LIST, TASK);
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::Token(TokenError::Unavailable)));
    assert_eq!(r.send(&tasks("DELETE", &one())), Err(Failure::NoApproval), "the failed attempt spent it");
    assert_eq!(rec.count(), 0);
}
