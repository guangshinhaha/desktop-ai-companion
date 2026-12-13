//! Mail follow-ups end to end with the real background process (#174, #314 item 2): the shell relay, the gate,
//! the store and `service/src/main.ts` all run; only Google and the model are stand-ins. Google is a recording
//! fake that answers with made-up threads, and the model route is the service's own mock, which replies with
//! a fixed sentence, so no follow-up is created here (the service's tests and `gmail_sync.rs` cover creation).
//! What this proves is the path: filters before any model call, the preview, the gate, and where tokens and
//! mail text do and do not go. Prototype build only; no real account, token or mail.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::background::Gate;
use companion_shell::connectors::gmail::{self, Host, MailHost, Outcome};
use companion_shell::connectors::relay::{HashKey, Incoming, Outgoing, Relay, Transport, TransportError, VaultTokens};
use companion_shell::connectors::vault::{MemoryVault, Secret, TokenVault};
use companion_shell::connectors::{Endpoints, GMAIL_SCOPE};
use companion_shell::rules::FixedZone;
use companion_shell::service::{StdioService, SyncHost, NODE_PATH, SCRIPT_PATH};
use companion_shell::store::{Fixed, Label, Store};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One connection id per test: tests that run side by side must not share the one-sync-at-a-time lock.
fn cid(name: &str) -> String {
    let fnv = |seed: u64| name.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("c{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}
const ACCESS: &str = "MARKER-ACCESS-7f3a";
const REFRESH: &str = "MARKER-REFRESH-2c9d";
const BODY_MARK: &str = "MARKER-BODY-9e1b";
const NOW: i64 = 1_800_000_000;
const CONNECTED: i64 = NOW - 86_400;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-gmail-e2e-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

// ---------------------------------------------------------------- made-up Gmail

fn b64url(s: &str) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let b = s.as_bytes();
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn message(id: &str, thread: &str, at_ms: i64, from: &str, subject: &str, text: &str, extra: &[(&str, &str)]) -> Value {
    let mut headers = vec![("From", from), ("To", "Ana <ana@example.com>"), ("Subject", subject), ("Date", "Sat, 12 Dec 2026 10:00:00 +0800")];
    headers.extend_from_slice(extra);
    json!({
        "id": id, "threadId": thread, "internalDate": at_ms.to_string(), "labelIds": ["INBOX", "CATEGORY_PERSONAL"],
        "payload": { "mimeType": "text/plain", "headers": headers.iter().map(|(n, v)| json!({"name": n, "value": v})).collect::<Vec<_>>(),
                     "body": { "size": text.len(), "data": b64url(text) } }
    })
}

/// Four threads: one that should reach the model, and one each for the address, marking and bulk filters.
fn mailbox() -> Vec<(String, Vec<Value>)> {
    let at = (NOW - 3_600) * 1000;
    vec![
        ("tgood".into(), vec![message("m1", "tgood", at, "Ben Lee <ben@example.net>", "Budget", &format!("Hi Ana, can you send the budget by Friday? {BODY_MARK} Thanks, Ben"), &[])]),
        ("tgov".into(), vec![message("m2", "tgov", at, "Officer <officer@agency.gov.sg>", "Meeting", "Please confirm the room.", &[])]),
        ("tmark".into(), vec![message("m3", "tmark", at, "Cy <cy@example.org>", "Plan", "This note is Restricted. Please keep it close.", &[])]),
        ("tbulk".into(), vec![message("m4", "tbulk", at, "News <news@example.com>", "Weekly", "Deals this week.", &[("List-Unsubscribe", "<mailto:unsub@example.com>")])]),
    ]
}

#[derive(Clone)]
struct Google {
    seen: Arc<Mutex<Vec<(String, String, String, Vec<(String, String)>)>>>,
    boxes: Arc<Vec<(String, Vec<Value>)>>,
}
impl Transport for Google {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError> {
        let headers = out.headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        self.seen.lock().unwrap().push((out.method.as_str().into(), out.host.into(), out.path.clone(), headers));
        let body = if out.path == "gmail/v1/users/me/threads" {
            json!({ "threads": self.boxes.iter().map(|(id, _)| json!({ "id": id })).collect::<Vec<_>>() })
        } else if let Some(id) = out.path.strip_prefix("gmail/v1/users/me/threads/") {
            match self.boxes.iter().find(|(t, _)| t == id) {
                Some((t, msgs)) => json!({ "id": t, "messages": msgs }),
                None => return Ok(Incoming { status: 404, body: b"{}".to_vec() }),
            }
        } else {
            return Ok(Incoming { status: 404, body: b"{}".to_vec() });
        };
        Ok(Incoming { status: 200, body: body.to_string().into_bytes() })
    }
}

// ---------------------------------------------------------------- a token endpoint

struct TokenServer {
    base: String,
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
    let s = server.clone();
    std::thread::spawn(move || {
        for mut req in s.incoming_requests() {
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            let ok = format!("{{\"access_token\":\"{ACCESS}\",\"expires_in\":3600,\"token_type\":\"Bearer\"}}");
            let _ = req.respond(tiny_http::Response::from_string(ok));
        }
    });
    TokenServer { base, server }
}

// ---------------------------------------------------------------- the host, recording everything the process said and was told

struct Recording<'a> {
    inner: Host<'a>,
    lines: Mutex<Vec<String>>,
}
impl SyncHost for Recording<'_> {
    fn line(&self, line: &Value) -> Value {
        let reply = self.inner.line(line);
        self.lines.lock().unwrap().push(format!("{line} => {reply}"));
        reply
    }
    fn model_call(&self, during: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), companion_shell::service::ModelRefusal> {
        self.lines.lock().unwrap().push("model slot".into());
        self.inner.model_call(during)
    }
}

impl MailHost for Recording<'_> {
    fn now(&self) -> i64 {
        self.inner.now()
    }
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

struct Rig {
    conn: String,
    dir: PathBuf,
    google: Google,
    relay: Relay,
    gate: Gate,
    service: StdioService,
    stderr: PathBuf,
    _ts: TokenServer,
}

fn rig(name: &str, cap: u32) -> Rig {
    let dir = tmp(name);
    let conn = cid(name);
    let mut s = open_at(&dir);
    s.add_connection(&conn, "google", "ana@example.com", Label::Personal, &format!("openid email {GMAIL_SCOPE}"), CONNECTED).unwrap();
    drop(s);
    let ts = token_server();
    let vault = Arc::new(MemoryVault::new());
    vault.add(&conn, &Secret { refresh_token: REFRESH.into(), client_id: "made-up-client".into(), client_secret: "made-up-secret".into(), scopes: "openid email".into() }).unwrap();
    let ep = Endpoints { auth: String::new(), token: format!("{}/token", ts.base), userinfo: String::new(), revoke: String::new() };
    let google = Google { seen: Arc::default(), boxes: Arc::new(mailbox()) };
    let d = dir.clone();
    let relay = Relay::new(Box::new(google.clone()), Box::new(VaultTokens::new(vault, ep)), Box::new(move |id| open_at(&d).may_sync(id)))
        .with_hash_key(HashKey::from_bytes([7u8; 32]));
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), cap);
    let stderr = dir.join("service.stderr");
    let service = StdioService::with_limits(Path::new(NODE_PATH), Path::new(SCRIPT_PATH), Duration::from_secs(60), Duration::from_secs(20)).unwrap().with_stderr_file(&stderr);
    Rig { conn, dir, google, relay, gate, service, stderr, _ts: ts }
}

impl Rig {
    fn used(&self) -> u64 {
        open_at(&self.dir).background_view_json(NOW, 100).unwrap()["used"].as_u64().unwrap()
    }
}

fn run(r: &Rig, confirm: bool) -> (Result<Outcome, gmail::MailError>, Vec<String>) {
    let open = || Ok(open_at(&r.dir));
    let clock = || NOW;
    let rec = Recording { inner: Host { relay: &r.relay, gate: &r.gate, now: &clock }, lines: Mutex::new(vec![]) };
    // `gmail::sync` takes the plain host; the recording one wraps it, so go through the same path by hand.
    let out = if confirm { gmail::confirm_with(&open, &r.service, &rec, &r.conn, &FixedZone(8 * 3600)) } else { gmail::sync_with(&open, &r.service, &rec, &r.conn, true, &FixedZone(8 * 3600)) };
    let lines = rec.lines.into_inner().unwrap();
    (out, lines)
}

#[test]
fn the_filters_run_before_the_model_the_preview_sends_nothing_and_a_confirm_makes_one_counted_call() {
    let r = rig("flow", 40);
    let (first, lines) = run(&r, false);
    let Ok(Outcome::Preview { texts, kept, dropped }) = first else { panic!("{first:?}") };
    assert_eq!(texts.len(), 1, "only the good thread reaches the preview: {texts:?}");
    assert!(texts[0].contains("can you send the budget by Friday?"));
    assert_eq!(kept, 1);
    assert_eq!(dropped, json!({ "address": 1, "marking": 1, "bulk": 1, "window": 0 }));
    // The text for the model holds no address.
    assert!(!texts[0].contains("example.net") && !texts[0].contains("ben@") && !texts[0].contains("gov.sg"));
    assert_eq!(r.used(), 0, "a preview makes no model call");
    assert!(!lines.iter().any(|l| l == "model slot"));
    // Only GETs on Gmail left the shell.
    let seen = r.google.seen.lock().unwrap().clone();
    assert!(!seen.is_empty() && seen.iter().all(|s| s.0 == "GET" && s.1 == "gmail.googleapis.com"), "{seen:?}");
    assert!(seen.iter().all(|s| !s.2.contains("attachments")));

    let (second, lines) = run(&r, true);
    let Ok(Outcome::Done { created, rejected, .. }) = second else { panic!("{second:?}") };
    assert_eq!(created, 0, "the mock route's reply is not a follow-up");
    assert_eq!(rejected, 1, "so it is counted and nothing is made");
    assert_eq!(r.used(), 1, "one call, through the gate");
    assert_eq!(lines.iter().filter(|l| *l == "model slot").count(), 1);
    assert!(open_at(&r.dir).list_items().unwrap().is_empty());
    assert!(open_at(&r.dir).gmail_state(&r.conn).unwrap().confirmed);
}

#[test]
fn a_used_cap_stops_extraction_and_says_when_it_waits_until() {
    let r = rig("cap", 0);
    assert!(matches!(run(&r, false).0, Ok(Outcome::Preview { .. })));
    let (done, _) = run(&r, true);
    let Ok(Outcome::Done { waiting: Some(w), created: 0, .. }) = done else { panic!("{done:?}") };
    assert_eq!(w.why, "capped");
    assert!(w.resumes_at.is_some());
    assert_eq!(r.used(), 0);
}

#[test]
fn no_token_and_no_mail_text_is_found_where_it_must_not_be() {
    let r = rig("marker", 40);
    let mut said = Vec::new();
    for confirm in [false, true] {
        let (out, lines) = run(&r, confirm);
        said.push(format!("{out:?}"));
        said.extend(lines);
    }
    // Everything the process asked for and was told, and everything the shell said about it.
    for text in &said {
        assert!(!text.contains(ACCESS) && !text.contains(REFRESH), "a token reached the process or a result: {text}");
    }
    // The access token went to Google in a header, and nowhere else.
    let seen = r.google.seen.lock().unwrap().clone();
    assert!(seen.iter().all(|s| s.3.iter().any(|(k, v)| k == "authorization" && v.contains(ACCESS))));
    assert!(seen.iter().all(|s| !s.2.contains(ACCESS)));
    // The process's own stderr: metadata only.
    let err = std::fs::read(&r.stderr).unwrap();
    for m in [ACCESS, REFRESH, BODY_MARK, "ana@example.com", "ben@example.net", "budget"] {
        assert!(!contains(&err, m), "{m} is in the process's stderr");
    }
    assert!(contains(&err, "\"outcome\""), "the process logged nothing, so the search above proved nothing");
    // The store folder and its audit trail: no token, and no mail body (bodies are never stored).
    let audit = open_at(&r.dir).export_audit().unwrap();
    for m in [ACCESS, REFRESH, BODY_MARK] {
        assert!(!audit.contains(m));
    }
    for e in std::fs::read_dir(&r.dir).unwrap() {
        let path = e.unwrap().path();
        if path == r.stderr {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        for m in [ACCESS, REFRESH, BODY_MARK] {
            assert!(!contains(&bytes, m), "{m} is in {path:?}");
        }
    }
}
