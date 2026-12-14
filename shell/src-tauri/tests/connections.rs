//! Connections and several accounts (#173, decision 0017). Prototype build only. Made-up accounts and marker
//! strings only; the provider is a fake on 127.0.0.1, the vault is memory, no real network and no keychain
//! (the one real-keychain test is `#[ignore]`d, as in tests/store.rs).
#![cfg(feature = "prototype")]

use companion_shell::connectors::oauth::{self, Redirect, WaitError};
use companion_shell::connectors::vault::{MemoryVault, Secret, TokenVault};
use companion_shell::connectors::{self, blocked, Client, ConnectError, Endpoints};
use companion_shell::store::{access_words, Action, Fixed, ItemDraft, ItemEvent, Kind, Label, Origin, Owner, Store, Via};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REFRESH: &str = "MARKER-REFRESH-5d1c";
const ACCESS: &str = "MARKER-ACCESS-9e2b";

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-connections-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

/// A second plain connection to the same file, for what the store API cannot do (and for attacking it).
fn side(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    c
}

fn count(dir: &Path, sql: &str) -> i64 {
    side(dir).query_row(sql, [], |r| r.get(0)).unwrap()
}

fn ids(dir: &Path) -> Vec<String> {
    let c = side(dir);
    let mut st = c.prepare("SELECT id FROM connections ORDER BY connected_at").unwrap();
    let rows = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    rows
}

/// A client with no proxy: nothing here may leave this machine.
fn plain() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).proxy(None).timeout_global(Some(Duration::from_secs(10))).build().into()
}

// ---------------------------------------------------------------- the fake provider

#[derive(Clone, Copy, PartialEq)]
enum TokenMode {
    Normal,
    Redirects,
    Fails,
    NoRefresh,
}

struct State {
    email: String,
    verified: bool,
    mode: TokenMode,
    revoke_status: u16,
    /// Did the token request's verifier hash to the challenge `/auth` saw?
    verifier_ok: Option<bool>,
    challenge: Option<String>,
    revoked: Vec<String>,
    scope: String,
}

struct Fake {
    base: String,
    state: Arc<Mutex<State>>,
    server: Arc<tiny_http::Server>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn query(url: &str) -> Vec<(String, String)> {
    url::Url::parse(&format!("http://x{url}")).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

fn fake() -> Fake {
    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let state = Arc::new(Mutex::new(State {
        email: "ana@example.com".into(),
        verified: true,
        mode: TokenMode::Normal,
        revoke_status: 200,
        verifier_ok: None,
        challenge: None,
        revoked: vec![],
        scope: "openid email".into(),
    }));
    let (s, st) = (server.clone(), state.clone());
    std::thread::spawn(move || {
        for mut req in s.incoming_requests() {
            let url = req.url().to_string();
            let path = url.split('?').next().unwrap_or("").to_string();
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            let json = |v: Value, code: u16| tiny_http::Response::from_string(v.to_string()).with_status_code(code).with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap());
            match path.as_str() {
                "/auth" => {
                    let q = query(&url);
                    let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
                    st.lock().unwrap().challenge = Some(get("code_challenge"));
                    // The browser's last step: send the user back to the loopback address.
                    let back = format!("{}/?code=made-up-code&state={}", get("redirect_uri"), get("state"));
                    let _ = plain().get(&back).call();
                    let _ = req.respond(tiny_http::Response::from_string("ok"));
                }
                "/token" => {
                    let form: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
                    let get = |k: &str| form.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
                    let mut s = st.lock().unwrap();
                    s.verifier_ok = Some(s.challenge.as_deref() == Some(oauth::challenge(&get("code_verifier")).as_str()));
                    let (mode, scope) = (s.mode, s.scope.clone());
                    drop(s);
                    let _ = match mode {
                        TokenMode::Redirects => req.respond(tiny_http::Response::empty(307).with_header(tiny_http::Header::from_bytes("Location", "/elsewhere").unwrap())),
                        // The provider's own words must never reach an error the app shows.
                        TokenMode::Fails => req.respond(json(json!({ "error": format!("invalid_grant {ACCESS} {REFRESH}") }), 400)),
                        TokenMode::NoRefresh => req.respond(json(json!({ "access_token": ACCESS, "scope": scope, "token_type": "Bearer" }), 200)),
                        TokenMode::Normal => req.respond(json(json!({ "access_token": ACCESS, "refresh_token": REFRESH, "scope": scope, "token_type": "Bearer", "expires_in": 3600 }), 200)),
                    };
                }
                "/userinfo" => {
                    let authed = req.headers().iter().any(|h| h.field.equiv("Authorization") && h.value.as_str() == format!("Bearer {ACCESS}"));
                    let s = st.lock().unwrap();
                    let _ = if authed { req.respond(json(json!({ "email": s.email, "email_verified": s.verified }), 200)) } else { req.respond(json(json!({}), 401)) };
                }
                "/revoke" => {
                    let token = url::form_urlencoded::parse(body.as_bytes()).find(|(k, _)| k == "token").map(|(_, v)| v.into_owned()).unwrap_or_default();
                    let mut s = st.lock().unwrap();
                    s.revoked.push(token);
                    let code = s.revoke_status;
                    drop(s);
                    let _ = req.respond(json(json!({}), code));
                }
                _ => {
                    let _ = req.respond(tiny_http::Response::empty(404));
                }
            }
        }
    });
    Fake { base, state, server }
}

impl Fake {
    fn endpoints(&self) -> Endpoints {
        Endpoints { auth: format!("{}/auth", self.base), token: format!("{}/token", self.base), userinfo: format!("{}/userinfo", self.base), revoke: format!("{}/revoke", self.base) }
    }
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap());
    }
    fn revoked(&self) -> Vec<String> {
        self.state.lock().unwrap().revoked.clone()
    }
}

fn client() -> Client {
    Client { id: "made-up-client".into(), secret: "made-up-client-secret".into() }
}

/// Signs in the way the shell does, but the "browser" is a thread that asks the fake's `/auth`, which sends
/// the redirect to the loopback listener.
fn sign(fake: &Fake, store: &mut Store, vault: &dyn TokenVault, email: &str, label: Label) -> Result<connectors::SignedIn, ConnectError> {
    fake.set(|s| s.email = email.into());
    let browser = |url: &str| {
        let url = url.to_string();
        std::thread::spawn(move || {
            let _ = plain().get(&url).call();
        });
        true
    };
    connectors::sign_in(store, vault, &fake.endpoints(), &client(), label, &browser, Duration::from_secs(10), 1_000)
}

fn audit_lines(store: &Store) -> Vec<Value> {
    store.export_audit().unwrap().lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn events(store: &Store) -> Vec<String> {
    audit_lines(store).iter().map(|r| r["event"].as_str().unwrap().to_string()).collect()
}

// ---------------------------------------------------------------- the store

#[test]
fn store_a_work_row_reads_back_off_and_cannot_sync() {
    let d = tmp("store-work");
    let mut s = open(&d);
    s.add_connection("c00000000000000000000000000000001", "google", "Ben@Example.com", Label::Work, "openid email", 5).unwrap();
    let rows = s.connections().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].enabled);
    assert_eq!(rows[0].label, Label::Work);
    assert_eq!(rows[0].address, "ben@example.com", "the address is stored lower-cased");
    assert!(!s.may_sync(&rows[0].id));
    s.verify_audit().unwrap();
}

#[test]
fn store_a_raw_update_cannot_turn_a_work_account_on() {
    let d = tmp("store-check");
    let mut s = open(&d);
    s.add_connection("c00000000000000000000000000000001", "google", "ben@example.com", Label::Work, "openid", 5).unwrap();
    let r = side(&d).execute("UPDATE connections SET enabled = 1 WHERE label = 'work'", []);
    assert!(r.is_err(), "the CHECK holds the rule for any writer");
    assert!(side(&d).execute("INSERT INTO connections (id, provider, address, label, enabled, scopes, connected_at) VALUES ('x','google','z@example.com','work',1,'',1)", []).is_err());
    assert!(!s.connections().unwrap()[0].enabled);
}

#[test]
fn store_pause_stops_a_personal_row_and_resume_restarts_it() {
    let d = tmp("store-pause");
    let mut s = open(&d);
    let id = "c00000000000000000000000000000002";
    s.add_connection(id, "google", "ana@example.com", Label::Personal, "openid email", 5).unwrap();
    assert!(s.may_sync(id));
    assert!(!s.may_sync("c00000000000000000000000000000009"), "no such connection");
    s.set_paused(true, 6).unwrap();
    assert!(s.paused().unwrap() && !s.may_sync(id));
    s.set_paused(true, 7).unwrap();
    s.set_paused(false, 8).unwrap();
    assert!(!s.paused().unwrap() && s.may_sync(id));
    assert_eq!(events(&s), ["connector_connected", "connectors_paused", "connectors_resumed"], "a call that changes nothing writes nothing");
    s.verify_audit().unwrap();
}

#[test]
fn store_no_audit_record_holds_an_address() {
    let d = tmp("store-audit");
    let mut s = open(&d);
    s.add_connection("c00000000000000000000000000000001", "google", "ana@example.com", Label::Personal, "openid email", 5).unwrap();
    s.record_refusal("google", "blocked_domain", 6).unwrap();
    s.set_paused(true, 7).unwrap();
    s.remove_connection("c00000000000000000000000000000001", true, 8).unwrap();
    let all = s.export_audit().unwrap();
    assert!(!all.contains('@') && !all.contains("example.com"));
    assert_eq!(events(&s), ["connector_connected", "connector_refused", "connectors_paused", "connector_removed"]);
    s.verify_audit().unwrap();
}

#[test]
fn store_the_view_has_the_address_label_access_and_last_sync_and_nothing_else() {
    let d = tmp("store-view");
    let mut s = open(&d);
    s.add_connection("c00000000000000000000000000000001", "google", "ana@example.com", Label::Personal, "openid email", 5).unwrap();
    s.add_connection("c00000000000000000000000000000002", "google", "ben@example.com", Label::Work, "openid", 6).unwrap();
    let v = s.connections_view_json().unwrap();
    assert_eq!(v["paused"], false);
    assert_eq!(
        v["connections"][0],
        json!({ "id": "c00000000000000000000000000000001", "provider": "google", "address": "ana@example.com", "label": "personal", "enabled": true, "access": "Sign-in and email address", "last_sync": null, "mail": false, "calendar": false, "notes": false, "tasks": false, "tasks_link": null })
    );
    assert_eq!(v["connections"][1]["enabled"], false);
    assert_eq!(v["connections"][1]["access"], "Sign-in");
    let keys: Vec<&String> = v["connections"][0].as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 12);
}

#[test]
fn store_access_words_are_plain_and_an_unknown_scope_says_so() {
    assert_eq!(access_words("openid email"), "Sign-in and email address");
    assert_eq!(access_words(""), "No access");
    assert_eq!(access_words("openid https://example.com/auth/other"), "Sign-in, Other access");
    assert_eq!(access_words("openid email https://www.googleapis.com/auth/tasks"), "Sign-in and email address, Read and change tasks");
    assert_eq!(access_words("a b c"), "Other access");
    // Google sends the email scope in its long form.
    assert_eq!(access_words("openid https://www.googleapis.com/auth/userinfo.email"), "Sign-in and email address");
    assert_eq!(access_words("https://www.googleapis.com/auth/userinfo.email"), "Email address");
}

#[test]
fn store_a_connection_id_must_be_opaque_hex() {
    let d = tmp("store-id");
    let mut s = open(&d);
    assert!(s.add_connection("ana@example.com", "google", "ana@example.com", Label::Personal, "", 1).is_err());
    assert!(s.remove_connection("1' OR '1'='1", false, 1).is_err());
}

#[test]
fn store_the_same_address_twice_is_refused() {
    let d = tmp("store-dup");
    let mut s = open(&d);
    s.add_connection("c00000000000000000000000000000001", "google", "ana@example.com", Label::Personal, "", 1).unwrap();
    assert!(s.add_connection("c00000000000000000000000000000002", "google", "ANA@example.com", Label::Work, "", 2).is_err());
    assert_eq!(s.connections().unwrap().len(), 1);
    assert_eq!(events(&s).len(), 1, "a refused row leaves no audit record");
}

// ---------------------------------------------------------------- the vault

fn secret() -> Secret {
    Secret { refresh_token: REFRESH.into(), client_id: "made-up-client".into(), client_secret: "made-up-client-secret".into(), scopes: "openid email".into() }
}

#[test]
fn vault_add_get_and_delete_round_trip_in_memory() {
    let v = MemoryVault::new();
    v.add("c1", &secret()).unwrap();
    assert_eq!(v.get("c1").unwrap(), Some(secret()));
    assert!(v.add("c1", &secret()).is_err(), "add-only: an item is never overwritten");
    assert_eq!(v.ids().unwrap(), ["c1"]);
    v.delete("c1").unwrap();
    v.delete("c1").unwrap();
    assert_eq!(v.get("c1").unwrap(), None);
}

#[test]
fn vault_a_secret_cannot_print_a_token() {
    let s = secret();
    for text in [format!("{s:?}"), format!("{s:#?}"), format!("{:?}", Some(&s)), format!("{:?}", client())] {
        assert!(!text.contains(REFRESH) && !text.contains("made-up-client"), "{text}");
    }
}

#[test]
fn vault_sweep_revokes_and_deletes_an_item_with_no_row_and_keeps_one_with_a_row() {
    let d = tmp("vault-sweep");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let kept = sign(&f, &mut s, &v, "ana@example.com", Label::Personal).unwrap().id;
    v.add("c00000000000000000000000000000abc", &Secret { refresh_token: "MARKER-ORPHAN".into(), ..secret() }).unwrap();
    assert_eq!(connectors::sweep_orphans(&s, &v, &f.endpoints()), 1);
    assert_eq!(v.ids().unwrap(), [kept]);
    assert_eq!(f.revoked(), ["MARKER-ORPHAN"]);
}

#[test]
fn vault_sweep_does_nothing_when_the_store_cannot_be_read() {
    let d = tmp("vault-sweep-fail");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    sign(&f, &mut s, &v, "ana@example.com", Label::Personal).unwrap();
    side(&d).execute_batch("DROP TABLE connections").unwrap();
    assert!(s.connections().is_err());
    assert_eq!(connectors::sweep_orphans(&s, &v, &f.endpoints()), 0);
    assert_eq!(v.ids().unwrap().len(), 1, "a store failure never wipes live tokens");
    assert!(f.revoked().is_empty());
}

#[cfg(not(feature = "no-keychain"))]
#[test]
#[ignore = "touches the real login keychain; run locally with -- --ignored"]
fn vault_keychain_round_trip_with_a_throwaway_service() {
    use companion_shell::connectors::vault::KeychainVault;
    let service = format!("sg.gov.grl.companion.test.173.{}", std::process::id());
    let v = KeychainVault::with_service(&service);
    let id = "c0000000000000000000000000000000f";
    v.add(id, &secret()).unwrap();
    assert!(v.add(id, &secret()).is_err());
    assert_eq!(v.get(id).unwrap(), Some(secret()));
    assert_eq!(v.ids().unwrap(), [id]);
    v.delete(id).unwrap();
    assert_eq!(v.get(id).unwrap(), None);
    assert!(v.ids().unwrap().is_empty());
}

// ---------------------------------------------------------------- PKCE and the loopback listener

#[test]
fn oauth_the_rfc_7636_vector_and_base64url() {
    assert_eq!(oauth::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    for (input, want) in [(&b""[..], ""), (b"f", "Zg"), (b"fo", "Zm8"), (b"foo", "Zm9v"), (&[0xfb, 0xff][..], "-_8")] {
        assert_eq!(oauth::base64url(input), want);
    }
    let (challenge, verifier, state) = oauth::pkce().unwrap();
    assert_eq!(verifier.len(), 43);
    assert_eq!(state.len(), 32);
    assert_eq!(challenge, oauth::challenge(&verifier));
    assert_ne!(oauth::pkce().unwrap().1, verifier);
}

fn get(port: u16, target: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

fn listening(state: &'static str, deadline: Duration) -> (u16, std::thread::JoinHandle<Result<Redirect, WaitError>>) {
    let l = oauth::bind().unwrap();
    let port = l.port();
    (port, std::thread::spawn(move || l.wait(state, deadline)))
}

#[test]
fn oauth_the_listener_is_on_127_0_0_1_only() {
    let l = oauth::bind().unwrap();
    assert_eq!(l.addr().unwrap().ip(), std::net::Ipv4Addr::LOCALHOST);
    assert_ne!(l.port(), 0);
}

#[test]
fn oauth_a_wrong_or_missing_state_does_not_use_up_the_one_accept() {
    let (port, h) = listening("right", Duration::from_secs(10));
    assert!(get(port, "/?code=stolen&state=wrong").contains("400"));
    assert!(get(port, "/?code=stolen").contains("400"));
    assert!(get(port, "/?state=right").contains("400"), "the right state with no code is not a sign-in");
    assert!(get(port, "/?code=good&state=right").contains("200"));
    assert_eq!(h.join().unwrap(), Ok(Redirect::Code("good".into())));
}

#[test]
fn oauth_an_idle_connection_cannot_stall_the_real_redirect() {
    let (port, h) = listening("right", Duration::from_secs(10));
    let _idle = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let t = Instant::now();
    get(port, "/?code=good&state=right");
    assert_eq!(h.join().unwrap(), Ok(Redirect::Code("good".into())));
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn oauth_a_browser_sized_request_gets_its_reply_and_no_reset() {
    for _ in 0..25 {
        let (port, h) = listening("right", Duration::from_secs(10));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        // Request line first, headers a moment later, as a browser's can arrive.
        write!(s, "GET /?code=good&state=right HTTP/1.1\r\n").unwrap();
        s.flush().unwrap();
        write!(s, "Host: 127.0.0.1\r\nCookie: {}\r\nAccept: */*\r\n\r\n", "x".repeat(1200)).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).expect("the reply arrives without a connection reset");
        assert!(out.contains("200") && out.contains("Signed in"), "{out}");
        assert_eq!(h.join().unwrap(), Ok(Redirect::Code("good".into())));
    }
}

#[test]
fn oauth_cancel_at_the_provider_ends_the_sign_in_at_once() {
    let (port, h) = listening("right", Duration::from_secs(10));
    get(port, "/?error=access_denied&state=right");
    assert_eq!(h.join().unwrap(), Ok(Redirect::Cancelled));
}

#[test]
fn oauth_the_deadline_ends_the_wait() {
    let (_, h) = listening("right", Duration::from_millis(300));
    assert_eq!(h.join().unwrap(), Err(WaitError::Timeout));
}

#[test]
fn oauth_the_port_refuses_once_the_right_request_has_come() {
    let (port, h) = listening("right", Duration::from_secs(10));
    get(port, "/?code=good&state=right");
    h.join().unwrap().unwrap();
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

// ---------------------------------------------------------------- sign-in

#[test]
fn signin_a_personal_account_is_stored_on_with_one_vault_item_and_one_record() {
    let d = tmp("signin-personal");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let got = sign(&f, &mut s, &v, "Ana@Example.com", Label::Personal).unwrap();
    assert!(got.enabled);
    let rows = s.connections().unwrap();
    assert_eq!((rows.len(), rows[0].enabled, rows[0].address.as_str(), rows[0].scopes.as_str()), (1, true, "ana@example.com", "openid email"));
    assert!(s.may_sync(&got.id));
    assert_eq!(v.ids().unwrap(), [got.id.clone()]);
    assert_eq!(v.get(&got.id).unwrap().unwrap().refresh_token, REFRESH);
    assert_eq!(events(&s), ["connector_connected"]);
    assert_eq!(f.state.lock().unwrap().verifier_ok, Some(true), "the verifier hashes to the challenge the provider saw");
    s.verify_audit().unwrap();
}

#[test]
fn signin_a_work_account_is_stored_off() {
    let d = tmp("signin-work");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let got = sign(&f, &mut s, &v, "ana@example.com", Label::Work).unwrap();
    assert!(!got.enabled);
    assert!(!s.connections().unwrap()[0].enabled);
    assert!(!s.may_sync(&got.id));
    s.verify_audit().unwrap();
}

fn refused(f: &Fake, d: &Path, s: &mut Store, v: &MemoryVault, email: &str) -> ConnectError {
    let before = f.revoked().len();
    let e = sign(f, s, v, email, Label::Personal).unwrap_err();
    assert_eq!(e, ConnectError::BlockedDomain, "{email}");
    assert_eq!(count(d, "SELECT count(*) FROM connections"), 0, "{email}: no row");
    assert!(v.ids().unwrap().is_empty(), "{email}: no vault item");
    assert_eq!(f.revoked(), vec![REFRESH.to_string(); before + 1], "{email}: the grant is ended");
    assert_eq!(*events(s).last().unwrap(), "connector_refused");
    e
}

#[test]
fn signin_a_blocked_domain_is_refused_with_nothing_stored_and_the_grant_revoked() {
    let d = tmp("signin-blocked");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    side(&d).execute("INSERT INTO settings (key, value) VALUES ('blocked_domains', 'example.org, other.test')", []).unwrap();
    for email in ["blocked@moe.gov.sg", "x@school.edu.sg", "Ana@MOE.GOV.SG", "a@moe.gov.sg.", "x@mail.example.org", "x@example.org", "a@m\u{fc}nchen.de"] {
        refused(&f, &d, &mut s, &v, email);
    }
    assert_eq!(f.revoked().len(), 7);
    assert_eq!(events(&s).len(), 7);
    s.verify_audit().unwrap();
    let all = s.export_audit().unwrap();
    assert!(all.contains("blocked_domain") && !all.contains("moe.gov.sg"));
}

#[test]
fn signin_a_lookalike_domain_is_not_refused() {
    let d = tmp("signin-lookalike");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    sign(&f, &mut s, &v, "ana@notgov.sg", Label::Personal).unwrap();
    assert!(!blocked("ana@notgov.sg", &[]) && !blocked("ana@gov.sg.example.com", &[]));
    assert!(blocked("a@gov.sg", &[]) && blocked("a", &[]) && blocked("a@", &[]) && blocked("a@b..sg", &[]));
}

#[test]
fn signin_an_unverified_address_is_refused() {
    let d = tmp("signin-unverified");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    f.set(|st| st.verified = false);
    assert_eq!(sign(&f, &mut s, &v, "ana@example.com", Label::Personal), Err(ConnectError::Unverified));
    assert_eq!(count(&d, "SELECT count(*) FROM connections"), 0);
    assert!(v.ids().unwrap().is_empty());
    assert_eq!(f.revoked(), [REFRESH]);
    assert_eq!(events(&s), ["connector_refused"]);
}

#[test]
fn signin_a_token_reply_that_redirects_fails_with_nothing_stored() {
    let d = tmp("signin-redirect");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    f.set(|st| st.mode = TokenMode::Redirects);
    assert!(matches!(sign(&f, &mut s, &v, "ana@example.com", Label::Personal), Err(ConnectError::Provider(_))));
    assert_eq!(count(&d, "SELECT count(*) FROM connections"), 0);
    assert!(v.ids().unwrap().is_empty());
}

/// A vault that cannot be written, like a locked or denied keychain.
struct DeniedVault;
impl TokenVault for DeniedVault {
    fn add(&self, _: &str, _: &Secret) -> Result<(), connectors::vault::VaultError> {
        Err(connectors::vault::VaultError::Failed)
    }
    fn get(&self, _: &str) -> Result<Option<Secret>, connectors::vault::VaultError> {
        Ok(None)
    }
    fn delete(&self, _: &str) -> Result<(), connectors::vault::VaultError> {
        Ok(())
    }
    fn ids(&self) -> Result<Vec<String>, connectors::vault::VaultError> {
        Ok(vec![])
    }
}

#[test]
fn signin_a_vault_that_cannot_be_written_still_ends_the_grant() {
    let d = tmp("signin-vault-denied");
    let f = fake();
    let mut s = open(&d);
    assert_eq!(sign(&f, &mut s, &DeniedVault, "ana@example.com", Label::Personal), Err(ConnectError::Vault));
    assert_eq!(f.revoked(), [REFRESH], "the refresh token is dropped, so this is the only chance to end it");
    assert_eq!(count(&d, "SELECT count(*) FROM connections"), 0);
}

#[test]
fn signin_a_store_that_cannot_be_read_still_ends_the_grant() {
    let d = tmp("signin-store-broken");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    side(&d).execute_batch("DROP TABLE connections").unwrap();
    assert_eq!(sign(&f, &mut s, &v, "ana@example.com", Label::Personal), Err(ConnectError::Store));
    assert_eq!(f.revoked(), [REFRESH]);
    assert!(v.ids().unwrap().is_empty());
}

#[test]
fn signin_a_reply_with_no_refresh_token_is_not_kept() {
    let d = tmp("signin-norefresh");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    f.set(|st| st.mode = TokenMode::NoRefresh);
    assert!(sign(&f, &mut s, &v, "ana@example.com", Label::Personal).is_err());
    assert_eq!(count(&d, "SELECT count(*) FROM connections"), 0);
    assert_eq!(f.revoked(), [ACCESS], "the grant is ended with the access token, the only one it has");
}

#[test]
fn signin_a_second_sign_in_of_the_same_address_is_refused_and_the_first_still_works() {
    let d = tmp("signin-twice");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let first = sign(&f, &mut s, &v, "ana@example.com", Label::Personal).unwrap();
    assert_eq!(sign(&f, &mut s, &v, "Ana@Example.com", Label::Work), Err(ConnectError::AlreadyConnected));
    assert_eq!(s.connections().unwrap().len(), 1);
    assert_eq!(v.ids().unwrap(), [first.id.clone()]);
    assert!(f.revoked().is_empty(), "revoking would end the existing grant too");
    assert!(s.may_sync(&first.id));
}

#[test]
fn signin_cancel_and_timeout_store_nothing() {
    let d = tmp("signin-cancel");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let cancel = |url: &str| {
        let q = query(&url.replacen(&f.base, "", 1));
        let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let back = format!("{}/?error=access_denied&state={}", get("redirect_uri"), get("state"));
        std::thread::spawn(move || {
            let _ = plain().get(&back).call();
        });
        true
    };
    let r = connectors::sign_in(&mut s, &v, &f.endpoints(), &client(), Label::Personal, &cancel, Duration::from_secs(10), 1);
    assert_eq!(r, Err(ConnectError::Cancelled));
    let r = connectors::sign_in(&mut s, &v, &f.endpoints(), &client(), Label::Personal, &|_| true, Duration::from_millis(200), 1);
    assert_eq!(r, Err(ConnectError::TimedOut));
    assert_eq!(connectors::sign_in(&mut s, &v, &f.endpoints(), &client(), Label::Personal, &|_| false, Duration::from_secs(1), 1), Err(ConnectError::Browser));
    assert_eq!(count(&d, "SELECT count(*) FROM connections"), 0);
    assert!(v.ids().unwrap().is_empty());
}

#[test]
fn signin_the_auth_url_asks_for_pkce_offline_access_and_a_loopback_redirect() {
    let d = tmp("signin-url");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let seen = Arc::new(Mutex::new(String::new()));
    let sink = seen.clone();
    let browser = move |url: &str| {
        *sink.lock().unwrap() = url.to_string();
        let url = url.to_string();
        std::thread::spawn(move || {
            let _ = plain().get(&url).call();
        });
        true
    };
    connectors::sign_in(&mut s, &v, &f.endpoints(), &client(), Label::Personal, &browser, Duration::from_secs(10), 1).unwrap();
    let url = seen.lock().unwrap().clone();
    let q = query(&url.replacen(&f.base, "", 1));
    let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
    assert_eq!((get("response_type"), get("code_challenge_method"), get("access_type"), get("prompt"), get("scope")), ("code", "S256", "offline", "consent", "openid email"));
    assert!(get("redirect_uri").starts_with("http://127.0.0.1:"));
    assert_eq!(get("state").len(), 32);
}

#[test]
fn signin_google_is_built_only_without_no_keychain() {
    assert_eq!(connectors::google_sign_in_built(), cfg!(not(feature = "no-keychain")));
    #[cfg(not(feature = "no-keychain"))]
    {
        let g = Endpoints::google();
        for url in [&g.auth, &g.token, &g.userinfo, &g.revoke] {
            assert!(url.starts_with("https://"), "{url}");
        }
    }
}

// ---------------------------------------------------------------- disconnect

fn item<'a>(title: &'a str, key: &'a str, account: Option<&'a str>) -> ItemDraft<'a> {
    ItemDraft {
        kind: Kind::Todo, title, why: "made-up reason", rule: "typed", owner: Owner::Me, account, external: None, subject: None,
        dedupe_key: key, due_at: None, action: Action::None, classification: "synthetic", origin: Origin::Typed,
    }
}

struct Setup {
    d: PathBuf,
    f: Fake,
    s: Store,
    v: MemoryVault,
    a: String,
    b: String,
    /// The first account's open item, and the first account's purged item.
    a_open: i64,
    a_purged: i64,
}

/// Two accounts, items under each, one purged item of the first account, one typed item, a notification.
fn setup(name: &str) -> Setup {
    let d = tmp(name);
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let a = sign(&f, &mut s, &v, "ana@example.com", Label::Personal).unwrap().id;
    let b = sign(&f, &mut s, &v, "ben@example.com", Label::Personal).unwrap().id;
    let a_open = s.upsert_item(&item("made-up a open", &format!("followup:gmail:{a}:t1:m1"), Some(&a)), Via::Sync, 10).unwrap();
    s.schedule_notification(a_open, 9_000).unwrap();
    let a_purged = s.upsert_item(&item("made-up a old", &format!("followup:gmail:{a}:t2:m2"), Some(&a)), Via::Sync, 10).unwrap();
    s.apply(a_purged, ItemEvent::Done, Via::Shell, None, 11).unwrap();
    assert_eq!(s.purge_items(10_000_000, 1).unwrap(), 1, "the closed item is purged: it keeps its key and loses its account");
    s.upsert_item(&item("made-up b open", &format!("followup:gmail:{b}:t1:m1"), Some(&b)), Via::Sync, 10).unwrap();
    s.upsert_item(&item("made-up typed", "todo:typed:1", None), Via::Shell, 10).unwrap();
    Setup { d, f, s, v, a, b, a_open, a_purged }
}

#[test]
fn disconnect_removes_the_row_the_vault_item_and_what_came_from_the_account() {
    let mut x = setup("disc-main");
    let out = connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), &x.a, 20).unwrap();
    assert_eq!((out.items, out.revoked), (2, true));
    assert_eq!(x.f.revoked(), [REFRESH]);
    assert_eq!(x.v.ids().unwrap(), [x.b.clone()]);
    assert_eq!(x.s.connections().unwrap().len(), 1);
    let titles: Vec<String> = x.s.list_items().unwrap().into_iter().map(|i| i.title).collect();
    assert_eq!(titles, ["made-up b open", "made-up typed"], "the other account's item and the typed item are kept");
    for id in [x.a_open, x.a_purged] {
        assert_eq!(count(&x.d, &format!("SELECT count(*) FROM item_events WHERE item = {id}")), 0);
        assert_eq!(count(&x.d, &format!("SELECT count(*) FROM notifications WHERE item = {id}")), 0);
        assert_eq!(count(&x.d, &format!("SELECT count(*) FROM items WHERE id = {id} AND title = '' AND purged_at IS NOT NULL AND account IS NULL")), 1, "blanked, not deleted");
    }
    assert_eq!(count(&x.d, &format!("SELECT count(*) FROM items WHERE account = '{0}' OR dedupe_key LIKE '%{0}%' OR title LIKE '%{0}%'", x.a)), 0);
    assert_eq!(count(&x.d, &format!("SELECT count(*) FROM items WHERE account = '{0}' OR dedupe_key LIKE '%{0}%'", x.b)), 1);
    assert_eq!(count(&x.d, "SELECT count(*) FROM item_events WHERE item NOT IN (SELECT id FROM items WHERE title = '')"), 2, "the other items keep their history");
    assert_eq!(events(&x.s).last().unwrap(), "connector_removed");
    x.s.verify_audit().unwrap();
}

#[test]
fn disconnect_also_deletes_a_repeating_series_made_from_the_accounts_to_do() {
    use companion_shell::rules::{Every, FixedZone};
    let zone = FixedZone(8 * 3600);
    let at = |days: i64| 1_800_000_000 + days * 86_400;
    let mut x = setup("disc-series");
    let todo = x.s.upsert_item(&item("MARKER-TASK-TEXT", &format!("todo:gtasks:{}:t9", x.a), Some(&x.a)), Via::Sync, at(0)).unwrap();
    x.s.set_schedule(todo, Every::Weekly, &zone, at(0)).unwrap();
    connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), &x.a, at(1)).unwrap();
    x.s.task_due_pass(&zone, at(15)).unwrap();
    assert_eq!(count(&x.d, "SELECT count(*) FROM rule_state WHERE schedule LIKE '%MARKER-TASK-TEXT%'"), 0, "the series is gone");
    assert_eq!(count(&x.d, "SELECT count(*) FROM items WHERE title LIKE '%MARKER-TASK-TEXT%'"), 0, "no item carries the text, before or after");
    x.s.verify_audit().unwrap();
}

#[test]
fn disconnect_a_removed_key_can_make_a_new_item_with_a_new_id() {
    let mut x = setup("disc-reuse");
    connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), &x.a, 20).unwrap();
    let again = x.s.upsert_item(&item("made-up a open", &format!("followup:gmail:{}:t1:m1", x.a), None), Via::Sync, 30).unwrap();
    assert!(again != x.a_open && again != x.a_purged, "a freed id is never handed to a stranger");
    assert_eq!(count(&x.d, &format!("SELECT count(*) FROM items WHERE id = {again} AND title <> ''")), 1);
}

#[test]
fn disconnect_still_deletes_locally_when_the_provider_will_not_revoke() {
    let mut x = setup("disc-revoke-fails");
    x.f.set(|s| s.revoke_status = 500);
    let out = connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), &x.a, 20).unwrap();
    assert!(!out.revoked);
    assert_eq!(x.s.connections().unwrap().len(), 1);
    assert_eq!(x.v.ids().unwrap(), [x.b.clone()]);
    let last = audit_lines(&x.s).pop().unwrap();
    assert_eq!(serde_json::from_str::<Value>(last["shown"].as_str().unwrap()).unwrap()["revoked"], false);
}

#[test]
fn disconnect_with_the_vault_item_already_gone_still_deletes_locally() {
    let mut x = setup("disc-no-secret");
    x.v.delete(&x.a).unwrap();
    let out = connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), &x.a, 20).unwrap();
    assert_eq!((out.items, out.revoked), (2, false));
    assert!(x.f.revoked().is_empty());
}

#[test]
fn disconnect_a_failed_transaction_leaves_the_row_the_items_and_the_vault_item() {
    let mut x = setup("disc-tx-fails");
    side(&x.d).execute_batch("CREATE TRIGGER refuse_remove BEFORE DELETE ON connections BEGIN SELECT RAISE(ABORT, 'no'); END;").unwrap();
    assert_eq!(connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), &x.a, 20), Err(ConnectError::Store));
    assert_eq!(x.s.connections().unwrap().len(), 2);
    assert!(x.v.get(&x.a).unwrap().is_some());
    assert_eq!(x.s.list_items().unwrap().len(), 3, "nothing was blanked");
    assert_eq!(events(&x.s).iter().filter(|e| *e == "connector_removed").count(), 0);
}

#[test]
fn disconnect_an_unknown_connection_is_an_error() {
    let mut x = setup("disc-unknown");
    assert!(connectors::disconnect(&mut x.s, &x.v, &x.f.endpoints(), "c00000000000000000000000000000fff", 20).is_err());
    assert_eq!(x.s.connections().unwrap().len(), 2);
}

// ---------------------------------------------------------------- no token anywhere but the vault

/// Every text and blob in every table of the store file, read through a side connection.
fn everything_in(dir: &Path) -> String {
    let c = side(dir);
    let tables: Vec<String> = {
        let mut st = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        rows
    };
    let mut out = String::new();
    for t in tables {
        let mut st = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let mut rows = st.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..n {
                match r.get_ref(i).unwrap() {
                    rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => out.push_str(&String::from_utf8_lossy(b)),
                    other => out.push_str(&format!("{other:?}")),
                }
                out.push('\n');
            }
        }
    }
    out
}

#[test]
fn marker_the_refresh_token_is_only_in_the_vault() {
    let d = tmp("marker");
    let f = fake();
    let mut s = open(&d);
    let v = MemoryVault::new();
    let a = sign(&f, &mut s, &v, "ana@example.com", Label::Personal).unwrap();
    let mut seen_errors: Vec<String> = vec![];
    let mut note = |e: ConnectError| seen_errors.push(format!("{e} | {e:?} | {}", e.kind()));

    // Every failure path once. The provider's own reply carries both markers; no error may repeat it.
    f.set(|st| st.mode = TokenMode::Fails);
    note(sign(&f, &mut s, &v, "ben@example.com", Label::Personal).unwrap_err());
    f.set(|st| st.mode = TokenMode::Redirects);
    note(sign(&f, &mut s, &v, "ben@example.com", Label::Personal).unwrap_err());
    f.set(|st| st.mode = TokenMode::Normal);
    note(sign(&f, &mut s, &v, "ana@example.com", Label::Personal).unwrap_err());
    note(sign(&f, &mut s, &v, "x@moe.gov.sg", Label::Personal).unwrap_err());
    f.set(|st| st.verified = false);
    note(sign(&f, &mut s, &v, "ben@example.com", Label::Personal).unwrap_err());
    f.set(|st| st.verified = true);
    note(connectors::disconnect(&mut s, &v, &f.endpoints(), "c00000000000000000000000000000fff", 3).unwrap_err());
    side(&d).execute_batch("CREATE TRIGGER refuse_remove BEFORE DELETE ON connections BEGIN SELECT RAISE(ABORT, 'no'); END;").unwrap();
    note(connectors::disconnect(&mut s, &v, &f.endpoints(), &a.id, 4).unwrap_err());
    side(&d).execute_batch("DROP TRIGGER refuse_remove").unwrap();

    s.set_paused(true, 5).unwrap();
    s.set_paused(false, 6).unwrap();
    let view = s.connections_view_json().unwrap().to_string();
    let audit = s.export_audit().unwrap();
    let store_text = everything_in(&d);
    let secret = v.get(&a.id).unwrap().unwrap();
    assert_eq!(secret.refresh_token, REFRESH, "positive control: the vault does hold it");
    connectors::disconnect(&mut s, &v, &f.endpoints(), &a.id, 7).unwrap();
    let after = everything_in(&d);

    for (what, text) in [("store", &store_text), ("store after disconnect", &after), ("audit", &audit), ("view", &view), ("errors", &seen_errors.join("\n"))] {
        for marker in [REFRESH, ACCESS, "made-up-client-secret", "made-up-client"] {
            assert!(!text.contains(marker), "{marker} found in {what}");
        }
    }
    assert!(seen_errors.len() == 7, "{seen_errors:?}");
    s.verify_audit().unwrap();
}

#[test]
fn marker_no_code_that_holds_a_token_can_print() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("connectors")).unwrap().map(|e| e.unwrap().path()).collect();
    files.push(root.join("store/connections.rs"));
    assert!(files.len() >= 4);
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        for bad in ["println!", "print!", "dbg!", "log::", "write!(std::io::stdout", "stdout()", "stderr()"] {
            assert!(!src.contains(bad), "{} uses {bad}", f.display());
        }
    }
}

#[test]
fn store_the_prototype_store_has_the_connections_table() {
    // The other builds never compile this file (cfg above), and the table is created only with `prototype`.
    let d = tmp("plain");
    let _ = open(&d);
    assert_eq!(count(&d, "SELECT count(*) FROM sqlite_master WHERE name = 'connections'"), 1);
}
