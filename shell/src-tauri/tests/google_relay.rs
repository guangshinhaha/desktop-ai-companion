//! The shell relay for Google requests (#268, decision 0017 section 5). Prototype build only. Made-up
//! connections, tokens and addresses; the "provider" is a recording fake or a server on 127.0.0.1. Nothing here
//! reaches the real network, and no account is real.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::connectors::relay::{check, Checked, Method, Refused, Request};
use serde_json::{json, Value};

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
