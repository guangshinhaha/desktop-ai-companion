//! The user's own model key (decision 0009, #168). Prototype build with `own-key` only: the default build has
//! none of this code, which `tests/own_key_absent.rs` checks in the binary.
//!
//! The shell holds the key. The background process builds a request body and hands it over in a `call` frame;
//! the shell checks the body against an allowlist, adds the address and the key, sends it over https and relays
//! the reply's lines back. The key is never written to the process's input, arguments, environment or logs, and
//! the web view has no command that reaches any of this.
//!
//! `OwnKey` has no `Debug`, `Display` or `Serialize`. Every error here is fixed text that names a field, never a
//! value. Tests use marker strings and a fake provider on this machine; no one types or reads a real key.

use serde_json::{json, Map, Value};
use std::io::{BufRead, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::Url;

/// The keychain item: one generic password, with only these two attributes (decision 0009).
pub const KEY_SERVICE: &str = "sg.gov.grl.companion.prototype.model-key";
pub const KEY_ACCOUNT: &str = "model-key";

/// Anthropic's address, headers and version are fixed here, not typed. The file `no-client-creds.test.js`
/// exempts is exactly this one.
const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_KEY_HEADER: &str = "x-api-key";
const ANTHROPIC_VERSION_HEADER: &str = "anthropic-version";
const ANTHROPIC_VERSION: &str = "2023-06-01";

pub const MAX_TOKENS: u64 = 4096;
/// One reply line, and the whole reply, the shell will relay.
pub const MAX_LINE: usize = 256 * 1024;
pub const MAX_REPLY: usize = 4 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(60);
const READ_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    Anthropic,
    OpenAi,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
        }
    }
    fn from_name(s: &str) -> Option<Provider> {
        match s {
            "anthropic" => Some(Provider::Anthropic),
            "openai" => Some(Provider::OpenAi),
            _ => None,
        }
    }
}

/// Why typed input was refused. Names the field only.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum InputError {
    Provider,
    BaseUrl,
    Model,
    Key,
}

impl InputError {
    pub fn plain(self) -> &'static str {
        match self {
            InputError::Provider => "Choose a provider.",
            InputError::BaseUrl => "For Anthropic leave the base URL empty. For OpenAI-compatible it must be an https address with no user name, query or fragment.",
            InputError::Model => "The model name is missing, too long or has odd characters.",
            InputError::Key => "The key is missing, too long or has spaces or odd characters.",
        }
    }
}

/// The key, with what a request needs. No `Debug`, `Display` or `Serialize`.
pub struct OwnKey {
    provider: Provider,
    /// The full address a request goes to.
    endpoint: Url,
    model: String,
    key: String,
}

fn plain_text(s: &str, max: usize) -> bool {
    !s.is_empty() && s.chars().count() <= max && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// A key goes into an HTTP header, so it must be visible ASCII. A pasted zero-width space would pass `plain_text`
/// and then fail every send as "could not reach the provider".
fn header_safe(s: &str) -> bool {
    s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

impl OwnKey {
    /// The one constructor for typed or stored input. Anthropic takes no `base_url`: its address is fixed, and a typed one is refused.
    pub fn parse(provider: &str, base_url: &str, model: &str, key: &str) -> Result<OwnKey, InputError> {
        let provider = Provider::from_name(provider).ok_or(InputError::Provider)?;
        let model = model.trim();
        if !plain_text(model, 200) {
            return Err(InputError::Model);
        }
        if !plain_text(key, 4096) || !header_safe(key) {
            return Err(InputError::Key);
        }
        let endpoint = match provider {
            Provider::Anthropic => {
                // Its address is fixed. A typed base URL would be dropped without a word and the key sent to
                // Anthropic instead of the gateway the user meant, so refuse it.
                if !base_url.trim().is_empty() {
                    return Err(InputError::BaseUrl);
                }
                Url::parse(ANTHROPIC_URL).map_err(|_| InputError::BaseUrl)?
            }
            Provider::OpenAi => {
                let mut url = Url::parse(base_url.trim()).map_err(|_| InputError::BaseUrl)?;
                let ok = url.scheme() == "https"
                    && url.host().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none();
                if !ok {
                    return Err(InputError::BaseUrl);
                }
                url.path_segments_mut().map_err(|_| InputError::BaseUrl)?.pop_if_empty().push("chat").push("completions");
                url
            }
        };
        Ok(OwnKey { provider, endpoint, model: model.to_string(), key: key.to_string() })
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    /// True when `text` holds the key. Used to refuse a reply line that echoes it.
    pub fn is_in(&self, text: &str) -> bool {
        text.contains(&self.key)
    }
    /// Same provider and model as `other`: what a turn started with must still be what is stored when it calls.
    pub fn same_route(&self, other: &OwnKey) -> bool {
        self.provider == other.provider && self.model == other.model && self.key == other.key && self.endpoint == other.endpoint
    }

    /// The keychain secret: one JSON object. Anthropic stores no `base_url`.
    pub fn to_secret(&self) -> Vec<u8> {
        let mut o = Map::new();
        o.insert("provider".into(), json!(self.provider.name()));
        if self.provider == Provider::OpenAi {
            let mut base = self.endpoint.clone();
            if let Ok(mut p) = base.path_segments_mut() {
                p.pop().pop();
            }
            o.insert("base_url".into(), json!(base.as_str()));
        }
        o.insert("model".into(), json!(self.model));
        o.insert("key".into(), json!(self.key));
        Value::Object(o).to_string().into_bytes()
    }

    /// Reads a stored secret through `parse`, so a stored item meets the same rules as typed input.
    pub fn from_secret(bytes: &[u8]) -> Option<OwnKey> {
        let v: Value = serde_json::from_slice(bytes).ok()?;
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        OwnKey::parse(s("provider")?, s("base_url").unwrap_or(""), s("model")?, s("key")?).ok()
    }

    /// The route the background process sees: provider and model, never the key or the address.
    pub fn route(&self) -> Value {
        json!({ "provider": self.provider.name(), "model": self.model })
    }

    /// A key aimed at any address, for tests that talk to a fake provider on this machine.
    #[cfg(test)]
    pub fn for_test(provider: Provider, endpoint: &str, model: &str, key: &str) -> OwnKey {
        OwnKey { provider, endpoint: Url::parse(endpoint).unwrap(), model: model.into(), key: key.into() }
    }
}

// ---- the keychain and the cache in front of it ----

/// A keychain failure. Carries no detail: a denied prompt and a locked keychain read the same to the officer.
#[derive(Debug, PartialEq, Eq)]
pub struct KeyError;

/// What the vault needs from a store. The real one is the login keychain; tests use `MemStore`.
pub trait KeyStore: Send + Sync {
    /// `Ok(None)` only when there is no item. Any other failure is an error, never "no key".
    fn get(&self) -> Result<Option<Vec<u8>>, KeyError>;
    fn put(&self, secret: &[u8]) -> Result<(), KeyError>;
    /// Deleting when there is no item succeeds.
    fn delete(&self) -> Result<(), KeyError>;
}

/// errSecItemNotFound
const NOT_FOUND: i32 = -25300;

pub struct KeychainStore {
    service: String,
    account: String,
}

impl KeychainStore {
    pub fn new(service: &str, account: &str) -> KeychainStore {
        KeychainStore { service: service.into(), account: account.into() }
    }
}

impl KeyStore for KeychainStore {
    fn get(&self) -> Result<Option<Vec<u8>>, KeyError> {
        match security_framework::passwords::get_generic_password(&self.service, &self.account) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(_) => Err(KeyError),
        }
    }
    fn put(&self, secret: &[u8]) -> Result<(), KeyError> {
        security_framework::passwords::set_generic_password(&self.service, &self.account, secret).map_err(|_| KeyError)
    }
    fn delete(&self) -> Result<(), KeyError> {
        match security_framework::passwords::delete_generic_password(&self.service, &self.account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(_) => Err(KeyError),
        }
    }
}

/// In-memory store for tests, so CI never reads the login keychain. `fail` makes every call fail.
#[cfg(test)]
pub struct MemStore {
    pub item: Mutex<Option<Vec<u8>>>,
    pub fail: AtomicBool,
}

#[cfg(test)]
impl MemStore {
    pub fn new() -> MemStore {
        MemStore { item: Mutex::new(None), fail: AtomicBool::new(false) }
    }
}

#[cfg(test)]
impl Default for MemStore {
    fn default() -> Self {
        MemStore::new()
    }
}

#[cfg(test)]
impl KeyStore for MemStore {
    fn get(&self) -> Result<Option<Vec<u8>>, KeyError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(KeyError);
        }
        Ok(self.item.lock().map_err(|_| KeyError)?.clone())
    }
    fn put(&self, secret: &[u8]) -> Result<(), KeyError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(KeyError);
        }
        *self.item.lock().map_err(|_| KeyError)? = Some(secret.to_vec());
        Ok(())
    }
    fn delete(&self) -> Result<(), KeyError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(KeyError);
        }
        *self.item.lock().map_err(|_| KeyError)? = None;
        Ok(())
    }
}

/// The key in memory after the first read, so one keychain prompt does not become one per chat. Removing
/// the key clears the item and the copy under the same lock.
pub struct Vault {
    store: Box<dyn KeyStore>,
    /// None: not read yet. Some(None): read, and there is no key.
    cache: Mutex<Option<Option<Arc<OwnKey>>>>,
}

impl Vault {
    pub fn new(store: Box<dyn KeyStore>) -> Vault {
        Vault { store, cache: Mutex::new(None) }
    }

    /// This build's vault, on the login keychain.
    pub fn keychain() -> Vault {
        Vault::new(Box::new(KeychainStore::new(KEY_SERVICE, KEY_ACCOUNT)))
    }

    /// The one vault the app uses, shared by chat and the tray items.
    pub fn app() -> Arc<Vault> {
        static V: std::sync::OnceLock<Arc<Vault>> = std::sync::OnceLock::new();
        V.get_or_init(|| Arc::new(Vault::keychain())).clone()
    }

    /// The key, if there is one. A keychain error or an item that does not parse is an error, never "no key".
    pub fn get(&self) -> Result<Option<Arc<OwnKey>>, KeyError> {
        let mut cache = self.cache.lock().map_err(|_| KeyError)?;
        if let Some(c) = cache.as_ref() {
            return Ok(c.clone());
        }
        let loaded = match self.store.get()? {
            None => None,
            Some(bytes) => Some(Arc::new(OwnKey::from_secret(&bytes).ok_or(KeyError)?)),
        };
        *cache = Some(loaded.clone());
        Ok(loaded)
    }

    pub fn set(&self, key: OwnKey) -> Result<(), KeyError> {
        let mut cache = self.cache.lock().map_err(|_| KeyError)?;
        self.store.put(&key.to_secret())?;
        *cache = Some(Some(Arc::new(key)));
        Ok(())
    }

    /// Deletes the item and drops the copy. If the delete fails, both stay as they were.
    pub fn remove(&self) -> Result<(), KeyError> {
        let mut cache = self.cache.lock().map_err(|_| KeyError)?;
        self.store.delete()?;
        *cache = Some(None);
        Ok(())
    }
}

// ---- the allowlist ----

/// A body the shell will not send. Fixed text; it says which rule, never what the value was.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

fn obj_keys<'a>(v: &'a Value, allowed: &[&str]) -> Result<&'a Map<String, Value>, Refused> {
    let m = v.as_object().ok_or(Refused("not an object"))?;
    if m.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(Refused("a field that is not on the list"));
    }
    Ok(m)
}

/// Checks `body` against the allowlist for `key`'s provider and returns it rebuilt. Any field not listed is
/// refused, not dropped, so a request that asks for a provider-side tool, a search or a connector never goes
/// out in a trimmed form. `tools` is not listed: chat has no tools at all (decision 0011).
pub fn checked_body(key: &OwnKey, body: &Value) -> Result<Value, Refused> {
    let anthropic = key.provider == Provider::Anthropic;
    let allowed: &[&str] = if anthropic { &["model", "max_tokens", "system", "messages", "stream"] } else { &["model", "messages", "stream"] };
    let m = obj_keys(body, allowed)?;
    // The model must be the stored one: some providers turn on search by model name.
    if m.get("model").and_then(Value::as_str) != Some(key.model.as_str()) {
        return Err(Refused("model"));
    }
    if m.get("stream") != Some(&Value::Bool(true)) {
        return Err(Refused("stream"));
    }
    let mut out = Map::new();
    out.insert("model".into(), json!(key.model));
    if anthropic {
        match m.get("max_tokens").and_then(Value::as_u64) {
            Some(n) if (1..=MAX_TOKENS).contains(&n) => out.insert("max_tokens".into(), json!(n)),
            _ => return Err(Refused("max_tokens")),
        };
        if let Some(s) = m.get("system") {
            out.insert("system".into(), json!(s.as_str().ok_or(Refused("system"))?));
        }
    }
    let list = m.get("messages").and_then(Value::as_array).filter(|l| !l.is_empty()).ok_or(Refused("messages"))?;
    let mut messages = Vec::with_capacity(list.len());
    for msg in list {
        let mm = obj_keys(msg, &["role", "content"]).map_err(|_| Refused("message"))?;
        let role = mm.get("role").and_then(Value::as_str).ok_or(Refused("message"))?;
        let ok_role = matches!(role, "user" | "assistant") || (!anthropic && role == "system");
        let content = mm.get("content").and_then(Value::as_str).ok_or(Refused("message"))?;
        if !ok_role || mm.len() != 2 {
            return Err(Refused("message"));
        }
        messages.push(json!({ "role": role, "content": content }));
    }
    out.insert("messages".into(), Value::Array(messages));
    out.insert("stream".into(), Value::Bool(true));
    Ok(Value::Object(out))
}

// ---- the call ----

/// What the call reports back, in order: a status (0 when there was no answer), then lines, then `End` or `Failed`.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum CallEv {
    Status(u16),
    Data(String),
    End,
    Failed,
}

impl CallEv {
    /// The relay frame the background process reads.
    pub fn frame(&self, id: u64) -> String {
        let call = match self {
            CallEv::Status(n) => json!({ "status": n }),
            CallEv::Data(d) => json!({ "data": d }),
            CallEv::End => json!({ "end": true }),
            CallEv::Failed => json!({ "failed": true }),
        };
        json!({ "id": id, "call": call }).to_string()
    }
}

/// Reads one line of at most `MAX_LINE` bytes. `Ok(None)` at the end of the stream; an error for a longer line.
fn read_limited_line(r: &mut impl BufRead, buf: &mut Vec<u8>) -> Result<bool, ()> {
    buf.clear();
    let n = r.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', buf).map_err(|_| ())?;
    if n == 0 {
        return Ok(false);
    }
    if buf.len() > MAX_LINE {
        return Err(());
    }
    Ok(true)
}

/// Sends `body` to the provider and reports each step through `out` (which returns false to stop). Only a 200
/// body is relayed; for any other status only the number is, because providers quote part of a bad key in a 401.
/// Blocks, so call it from its own thread.
pub fn send(key: &OwnKey, body: &Value, cancel: &AtomicBool, out: &mut dyn FnMut(CallEv) -> bool) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(!cfg!(test))
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(RESPONSE_TIMEOUT))
        .timeout_per_read(Some(READ_TIMEOUT))
        .build()
        .into();
    let mut req = agent.post(key.endpoint.as_str()).header("content-type", "application/json");
    req = match key.provider {
        Provider::Anthropic => req.header(ANTHROPIC_KEY_HEADER, &key.key).header(ANTHROPIC_VERSION_HEADER, ANTHROPIC_VERSION),
        Provider::OpenAi => req.header("authorization", format!("Bearer {}", key.key)),
    };
    let mut resp = match req.send(body.to_string().as_bytes()) {
        Ok(r) => r,
        Err(_) => {
            out(CallEv::Status(0));
            out(CallEv::Failed);
            return;
        }
    };
    let status = resp.status().as_u16();
    if !out(CallEv::Status(status)) {
        return;
    }
    if status != 200 {
        out(CallEv::Failed);
        return;
    }
    let mut reader = std::io::BufReader::new(resp.body_mut().as_reader());
    let (mut buf, mut total) = (Vec::new(), 0usize);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        match read_limited_line(&mut reader, &mut buf) {
            Ok(false) => {
                out(CallEv::End);
                return;
            }
            Ok(true) => {}
            Err(()) => {
                out(CallEv::Failed);
                return;
            }
        }
        total += buf.len();
        let line = match std::str::from_utf8(&buf) {
            Ok(s) => s.trim_end_matches(['\r', '\n']),
            Err(_) => {
                out(CallEv::Failed);
                return;
            }
        };
        if total > MAX_REPLY {
            out(CallEv::Failed);
            return;
        }
        if line.is_empty() {
            continue;
        }
        if !out(CallEv::Data(line.to_string())) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    //! Made-up text and a made-up key only. The provider is a fake on this machine; the keychain is `MemStore`.
    //! The test-only `OwnKey::for_test` allows http to 127.0.0.1, so no shipped build can send anywhere but https.
    use super::*;
    use crate::chat::{SendError, Service};
    use crate::service::{StdioService, NODE_PATH, SCRIPT_PATH};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicUsize;

    const MARKER: &str = "marker-key-168";

    // ---- a fake provider ----

    #[derive(Clone, Debug)]
    struct Seen {
        path: String,
        headers: Vec<(String, String)>,
        body: String,
    }
    impl Seen {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
        }
    }
    struct Answer {
        status: u16,
        body: String,
        headers: Vec<(String, String)>,
    }
    fn ok(body: &str) -> Answer {
        Answer { status: 200, body: body.to_string(), headers: vec![] }
    }
    fn status(n: u16, body: &str) -> Answer {
        Answer { status: n, body: body.to_string(), headers: vec![] }
    }

    struct Fake {
        port: u16,
        seen: Arc<Mutex<Vec<Seen>>>,
        stop: Arc<AtomicBool>,
    }
    impl Fake {
        fn start(answer: impl Fn(usize, &Seen) -> Answer + Send + 'static) -> Fake {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let port = server.server_addr().to_ip().unwrap().port();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let (s2, st2) = (seen.clone(), stop.clone());
            std::thread::spawn(move || {
                while !st2.load(Ordering::SeqCst) {
                    let Ok(Some(mut rq)) = server.recv_timeout(Duration::from_millis(50)) else { continue };
                    let mut body = String::new();
                    let _ = rq.as_reader().read_to_string(&mut body);
                    let headers = rq.headers().iter().map(|h| (h.field.to_string(), h.value.to_string())).collect();
                    let this = Seen { path: rq.url().to_string(), headers, body };
                    let n = {
                        let mut g = s2.lock().unwrap();
                        g.push(this.clone());
                        g.len()
                    };
                    let a = answer(n, &this);
                    let mut resp = tiny_http::Response::from_string(a.body).with_status_code(a.status);
                    for (k, v) in a.headers {
                        resp.add_header(tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
                    }
                    let _ = rq.respond(resp);
                }
            });
            Fake { port, seen, stop }
        }
        fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }
        fn count(&self) -> usize {
            self.seen.lock().unwrap().len()
        }
        fn seen(&self) -> Vec<Seen> {
            self.seen.lock().unwrap().clone()
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    const A_SSE: &str = "event: message_start\ndata: {\"type\":\"message_start\"}\n\n\
        event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi \"}}\n\n\
        event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"there\"}}\n\n\
        event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    const O_SSE: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hi \"}}]}\n\n\
        data: {\"choices\":[{\"delta\":{\"content\":\"there\"},\"finish_reason\":\"stop\"}]}\n\n\
        data: [DONE]\n\n";
    const MOCK: &str = "This is a mock reply. No model is connected.";

    fn anthropic_key(f: &Fake) -> OwnKey {
        OwnKey::for_test(Provider::Anthropic, &f.url("/x"), "model-a", MARKER)
    }
    fn openai_key(f: &Fake) -> OwnKey {
        OwnKey::for_test(Provider::OpenAi, &f.url("/x/chat/completions"), "model-o", MARKER)
    }
    fn vault_with(key: Option<OwnKey>) -> (Arc<Vault>, Arc<MemStore>) {
        struct Shared(Arc<MemStore>);
        impl KeyStore for Shared {
            fn get(&self) -> Result<Option<Vec<u8>>, KeyError> {
                self.0.get()
            }
            fn put(&self, s: &[u8]) -> Result<(), KeyError> {
                self.0.put(s)
            }
            fn delete(&self) -> Result<(), KeyError> {
                self.0.delete()
            }
        }
        let mem = Arc::new(MemStore::new());
        let vault = Arc::new(Vault::new(Box::new(Shared(mem.clone()))));
        if let Some(k) = key {
            vault.set(k).unwrap();
        }
        (vault, mem)
    }
    fn msgs(text: &str) -> Value {
        json!([{ "role": "user", "content": text }])
    }
    fn ask(svc: &StdioService, level: &str) -> (Result<(), SendError>, String) {
        let mut got = String::new();
        let r = svc.chat(&json!({ "classification": level, "messages": msgs("hello") }), &mut |t| got.push_str(t));
        (r.map(|_| ()), got)
    }
    fn real_service(vault: Arc<Vault>) -> StdioService {
        StdioService::prototype().with_vault(vault)
    }
    fn tmp(name: &str) -> PathBuf {
        // A counter, not the clock: two tests starting in the same tick must not share a folder.
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("companion-ownkey-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn script_service(vault: Arc<Vault>, script_body: &str) -> StdioService {
        let dir = tmp("script");
        let script = dir.join("svc.sh");
        std::fs::write(&script, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        StdioService::with_limits(Path::new("/bin/sh"), &script, Duration::from_secs(60), Duration::from_secs(5)).unwrap().with_vault(vault).with_call_wait(Duration::from_secs(5))
    }

    // ---- input and the keychain secret ----

    #[test]
    fn typed_input_is_checked_and_the_error_names_the_field_only() {
        assert!(OwnKey::parse("anthropic", "", "m", MARKER).is_ok());
        assert_eq!(OwnKey::parse("anthropic", "https://gateway.example/v1", "m", MARKER).err(), Some(InputError::BaseUrl), "a gateway's key must not go to Anthropic");
        assert_eq!(OwnKey::parse("anthropic", "http://ignored.invalid", "m", MARKER).err(), Some(InputError::BaseUrl));
        assert_eq!(OwnKey::parse("anthropic", "", "m", "key\u{200b}zero-width").err(), Some(InputError::Key), "a key that cannot go in a header is refused up front");
        assert_eq!(OwnKey::parse("openai", "https://example.invalid/x", "m", "k\u{e9}y").err(), Some(InputError::Key));
        assert!(OwnKey::parse("openai", "https://example.invalid/x", "m", MARKER).is_ok());
        assert_eq!(OwnKey::parse("other", "", "m", MARKER).err(), Some(InputError::Provider));
        for bad in ["http://example.invalid/x", "https://user@example.invalid/x", "https://u:p@example.invalid/x", "https://example.invalid/x?a=b", "https://example.invalid/x#f", "example.invalid", "", "ftp://example.invalid"] {
            assert_eq!(OwnKey::parse("openai", bad, "m", MARKER).err(), Some(InputError::BaseUrl), "{bad}");
        }
        assert_eq!(OwnKey::parse("openai", "https://example.invalid/x", "", MARKER).err(), Some(InputError::Model));
        assert_eq!(OwnKey::parse("openai", "https://example.invalid/x", &"m".repeat(201), MARKER).err(), Some(InputError::Model));
        for bad in ["", "has space", "line\nbreak", "tab\tkey", "nul\0key", &"k".repeat(4097)] {
            assert_eq!(OwnKey::parse("openai", "https://example.invalid/x", "m", bad).err(), Some(InputError::Key), "{bad:?}");
        }
        // The message names a field and never a value.
        for e in [InputError::Provider, InputError::BaseUrl, InputError::Model, InputError::Key] {
            assert!(!e.plain().contains(MARKER));
        }
    }

    #[test]
    fn the_address_comes_from_the_base_url_with_or_without_a_trailing_slash() {
        let a = OwnKey::parse("openai", "https://example.invalid/x", "m", MARKER).unwrap();
        let b = OwnKey::parse("openai", "https://example.invalid/x/", "m", MARKER).unwrap();
        let c = OwnKey::parse("openai", "https://example.invalid", "m", MARKER).unwrap();
        assert_eq!(a.endpoint.as_str(), "https://example.invalid/x/chat/completions");
        assert_eq!(b.endpoint.as_str(), a.endpoint.as_str());
        assert_eq!(c.endpoint.as_str(), "https://example.invalid/chat/completions");
    }

    #[test]
    fn the_secret_is_one_json_object_and_anthropic_stores_no_address() {
        let a = OwnKey::parse("anthropic", "", "model-a", MARKER).unwrap();
        let v: Value = serde_json::from_slice(&a.to_secret()).unwrap();
        assert_eq!(v, json!({ "provider": "anthropic", "model": "model-a", "key": MARKER }));
        let o = OwnKey::parse("openai", "https://example.invalid/x", "model-o", MARKER).unwrap();
        let v: Value = serde_json::from_slice(&o.to_secret()).unwrap();
        assert_eq!(v, json!({ "provider": "openai", "base_url": "https://example.invalid/x", "model": "model-o", "key": MARKER }));
        let back = OwnKey::from_secret(&o.to_secret()).unwrap();
        assert!(back.same_route(&o));
        assert!(OwnKey::from_secret(b"not json").is_none());
        assert!(OwnKey::from_secret(br#"{"provider":"openai","base_url":"http://x.invalid","model":"m","key":"k"}"#).is_none(), "a stored item meets the same rules as typed input");
    }

    #[test]
    fn the_vault_reads_once_and_a_keychain_error_is_not_no_key() {
        let (vault, mem) = vault_with(None);
        assert!(vault.get().unwrap().is_none());
        mem.put(&OwnKey::parse("anthropic", "", "m", MARKER).unwrap().to_secret()).unwrap();
        assert!(vault.get().unwrap().is_none(), "the first read is kept");
        let fresh = Vault::new(Box::new(MemStore::new()));
        let m = MemStore::new();
        m.fail.store(true, Ordering::SeqCst);
        let broken = Vault::new(Box::new(m));
        assert_eq!(broken.get().err(), Some(KeyError), "an error is not 'no key'");
        assert!(fresh.get().unwrap().is_none());
        // An item that does not parse is an error too, never a silent mock.
        let junk = MemStore::new();
        junk.put(b"junk").unwrap();
        assert_eq!(Vault::new(Box::new(junk)).get().err(), Some(KeyError));
    }

    // ---- the allowlist ----

    fn a_body() -> Value {
        json!({ "model": "model-a", "max_tokens": 4096, "system": "s", "messages": [{ "role": "user", "content": "hi" }], "stream": true })
    }
    fn o_body() -> Value {
        json!({ "model": "model-o", "messages": [{ "role": "system", "content": "s" }, { "role": "user", "content": "hi" }], "stream": true })
    }

    #[test]
    fn a_listed_body_is_rebuilt_and_everything_else_is_refused_before_anything_is_sent() {
        let f = Fake::start(|_, _| ok(""));
        let (a, o) = (anthropic_key(&f), openai_key(&f));
        assert_eq!(checked_body(&a, &a_body()).unwrap(), a_body());
        assert_eq!(checked_body(&o, &o_body()).unwrap(), o_body());
        let mut no_system = a_body();
        no_system.as_object_mut().unwrap().remove("system");
        assert!(checked_body(&a, &no_system).is_ok());

        let with = |mut v: Value, k: &str, x: Value| {
            v[k] = x;
            v
        };
        let refused: Vec<(&OwnKey, Value, &str)> = vec![
            (&a, with(a_body(), "temperature", json!(0)), "unlisted field"),
            (&a, with(a_body(), "tools", json!([{ "type": "web_search_20250305", "name": "web_search" }])), "a provider-side tool"),
            (&a, with(a_body(), "tools", json!([])), "an empty tools list"),
            (&a, with(a_body(), "mcp_servers", json!([{ "type": "url", "url": "https://example.invalid", "name": "x" }])), "mcp_servers"),
            (&o, with(o_body(), "web_search_options", json!({})), "web_search_options"),
            (&o, with(o_body(), "tools", json!([{ "type": "function" }])), "an openai tool"),
            (&o, with(o_body(), "tool_choice", json!("auto")), "tool_choice"),
            (&a, with(a_body(), "model", json!("model-other")), "another model"),
            (&o, with(o_body(), "model", json!("model-other")), "another model, openai"),
            (&a, with(a_body(), "stream", json!(false)), "stream false"),
            (&o, with(o_body(), "stream", json!(null)), "stream null"),
            (&a, with(a_body(), "max_tokens", json!(0)), "max_tokens 0"),
            (&a, with(a_body(), "max_tokens", json!(4097)), "max_tokens too large"),
            (&a, with(a_body(), "max_tokens", json!("5")), "max_tokens text"),
            (&a, with(a_body(), "system", json!([{ "type": "text", "text": "s" }])), "system as an array"),
            (&a, with(a_body(), "messages", json!([{ "role": "user", "content": [{ "type": "text", "text": "x" }] }])), "array content"),
            (&o, with(o_body(), "messages", json!([{ "role": "user", "content": [{ "type": "image_url" }] }])), "array content, openai"),
            (&a, with(a_body(), "messages", json!([{ "role": "user", "content": "x", "name": "n" }])), "an extra key in a message"),
            (&a, with(a_body(), "messages", json!([{ "role": "system", "content": "x" }])), "a system message in an anthropic body"),
            (&o, with(o_body(), "messages", json!([{ "role": "tool", "content": "x" }])), "a tool role"),
            (&a, with(a_body(), "messages", json!([])), "no messages"),
            (&a, with(a_body(), "messages", json!("x")), "messages as text"),
            (&a, json!(["not", "an", "object"]), "not an object"),
        ];
        for (key, body, why) in &refused {
            // The whole path: a refused body is never handed to `send`.
            if let Ok(b) = checked_body(key, body) {
                send(key, &b, &AtomicBool::new(false), &mut |_| true);
            }
            assert!(checked_body(key, body).is_err(), "{why}");
        }
        assert_eq!(f.count(), 0, "the fake provider saw no connection at all");
    }

    // ---- sending ----

    fn run_send(key: &OwnKey, body: &Value) -> Vec<CallEv> {
        let mut evs = Vec::new();
        send(key, body, &AtomicBool::new(false), &mut |e| {
            evs.push(e);
            true
        });
        evs
    }

    #[test]
    fn anthropic_goes_to_its_address_with_its_headers_and_the_body_as_checked() {
        let f = Fake::start(|_, _| ok(A_SSE));
        let key = anthropic_key(&f);
        let evs = run_send(&key, &a_body());
        let seen = f.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].path, "/x");
        assert_eq!(seen[0].header("x-api-key"), Some(MARKER));
        assert_eq!(seen[0].header("anthropic-version"), Some("2023-06-01"));
        assert_eq!(seen[0].header("authorization"), None);
        assert_eq!(serde_json::from_str::<Value>(&seen[0].body).unwrap(), a_body());
        assert_eq!(evs.first(), Some(&CallEv::Status(200)));
        assert_eq!(evs.last(), Some(&CallEv::End));
        assert!(evs.iter().any(|e| *e == CallEv::Data("data: {\"type\":\"message_stop\"}".into())));
        assert!(!evs.contains(&CallEv::Data(String::new())), "blank lines are not relayed");
    }

    #[test]
    fn openai_compatible_uses_a_bearer_header_and_the_address_from_the_base() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let key = openai_key(&f);
        let evs = run_send(&key, &o_body());
        let seen = f.seen();
        assert_eq!(seen[0].path, "/x/chat/completions");
        assert_eq!(seen[0].header("authorization"), Some(format!("Bearer {MARKER}").as_str()));
        assert_eq!(seen[0].header("x-api-key"), None);
        assert_eq!(serde_json::from_str::<Value>(&seen[0].body).unwrap(), o_body());
        assert_eq!(evs.last(), Some(&CallEv::End));
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let target = Fake::start(|_, _| ok("elsewhere"));
        let to = target.url("/y");
        let f = Fake::start(move |_, _| Answer { status: 302, body: String::new(), headers: vec![("Location".into(), to.clone())] });
        let evs = run_send(&openai_key(&f), &o_body());
        assert_eq!(evs, vec![CallEv::Status(302), CallEv::Failed]);
        assert_eq!(target.count(), 0, "the key was not sent to the redirect target");
    }

    #[test]
    fn only_the_status_of_an_error_is_relayed_never_its_body() {
        // Providers quote part of a bad key in a 401 body.
        let f = Fake::start(|_, _| status(401, &format!("{{\"error\":\"bad key {MARKER}\"}}")));
        let evs = run_send(&openai_key(&f), &o_body());
        assert_eq!(evs, vec![CallEv::Status(401), CallEv::Failed]);
        assert!(!format!("{evs:?}").contains(MARKER));
    }

    #[test]
    fn no_answer_is_status_zero_and_a_long_line_or_a_huge_reply_fails() {
        let closed = OwnKey::for_test(Provider::OpenAi, "http://127.0.0.1:9/x/chat/completions", "m", MARKER);
        assert_eq!(run_send(&closed, &o_body()), vec![CallEv::Status(0), CallEv::Failed]);
        let long = Fake::start(|_, _| ok(&format!("data: {}\n", "a".repeat(MAX_LINE + 10))));
        let evs = run_send(&openai_key(&long), &o_body());
        assert_eq!(evs, vec![CallEv::Status(200), CallEv::Failed]);
        let line = format!("data: {}\n", "b".repeat(MAX_LINE - 20));
        let huge = Fake::start(move |_, _| ok(&line.repeat(20)));
        let evs = run_send(&openai_key(&huge), &o_body());
        assert_eq!(evs.last(), Some(&CallEv::Failed));
        assert!(evs.len() < 20, "it stopped before the end");
    }

    // ---- a turn, end to end through the real service ----

    #[test]
    fn a_service_made_by_prototype_has_no_vault() {
        assert!(!StdioService::prototype().has_vault(), "tests that start it must never read the login keychain");
        assert!(StdioService::prototype().with_vault(vault_with(None).0).has_vault());
    }

    #[test]
    fn both_providers_stream_a_reply_and_the_provider_gets_the_key_in_the_right_header() {
        for anthropic in [true, false] {
            let f = Fake::start(move |_, _| ok(if anthropic { A_SSE } else { O_SSE }));
            let key = if anthropic { anthropic_key(&f) } else { openai_key(&f) };
            let (vault, _) = vault_with(Some(key));
            let svc = real_service(vault);
            let (r, got) = ask(&svc, "synthetic");
            assert_eq!((r, got.as_str()), (Ok(()), "Hi there"), "anthropic={anthropic}");
            let seen = f.seen();
            assert_eq!(seen.len(), 1);
            let want = if anthropic { MARKER.to_string() } else { format!("Bearer {MARKER}") };
            assert_eq!(seen[0].header(if anthropic { "x-api-key" } else { "authorization" }), Some(want.as_str()));
            let body: Value = serde_json::from_str(&seen[0].body).unwrap();
            assert_eq!(body["stream"], json!(true));
            assert!(body.get("tools").is_none());
            // The next turn works on the same process.
            assert_eq!(ask(&svc, "personal").1, "Hi there");
        }
    }

    #[test]
    fn a_level_above_the_gate_sends_nothing_to_the_provider() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, _) = vault_with(Some(openai_key(&f)));
        let svc = real_service(vault);
        let (r, got) = ask(&svc, "official-open");
        assert_eq!((r, got.as_str()), (Err(SendError::AboveCeiling), ""));
        assert_eq!(f.count(), 0);
    }

    #[test]
    fn with_no_key_the_reply_is_the_mock_and_the_provider_is_never_called() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, _) = vault_with(None);
        let svc = real_service(vault);
        assert_eq!(ask(&svc, "synthetic"), (Ok(()), MOCK.to_string()));
        assert_eq!(f.count(), 0);
    }

    #[test]
    fn a_keychain_error_is_its_own_error_and_never_a_mock_reply() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, mem) = vault_with(None);
        mem.fail.store(true, Ordering::SeqCst);
        let svc = real_service(vault);
        let (r, got) = ask(&svc, "synthetic");
        assert_eq!((r, got.as_str()), (Err(SendError::KeyUnavailable), ""));
        assert_eq!(f.count(), 0);
    }

    #[test]
    fn a_provider_failure_gets_its_own_plain_error() {
        let cases: Vec<(Answer, SendError)> = vec![
            (status(401, "no"), SendError::KeyRefused),
            (status(403, "no"), SendError::KeyRefused),
            (status(500, "no"), SendError::ReplyFailed),
            (ok("data: {\"type\":\"message_start\"}\n\n"), SendError::ReplyFailed), // ends before message_stop
        ];
        for (answer, want) in cases {
            let cell = Mutex::new(Some(answer));
            let f = Fake::start(move |_, _| cell.lock().unwrap().take().unwrap());
            let (vault, _) = vault_with(Some(anthropic_key(&f)));
            let svc = real_service(vault);
            let (r, got) = ask(&svc, "synthetic");
            assert_eq!((r, got.as_str()), (Err(want), ""));
            assert!(svc.running(), "a failed call does not end the process: the next turn can use it");
        }
        let (vault, _) = vault_with(Some(OwnKey::for_test(Provider::OpenAi, "http://127.0.0.1:9/x/chat/completions", "m", MARKER)));
        assert_eq!(ask(&real_service(vault), "synthetic").0, Err(SendError::ProviderUnreachable));
    }

    #[test]
    fn a_reply_line_that_holds_the_key_fails_the_turn_and_is_never_shown() {
        for echo in ["in the first line", "after a good line"] {
            let line = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"here it is {MARKER}\"}}}}]}}\n\n");
            let body = if echo == "in the first line" { line } else { format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"ok \"}}}}]}}\n\n{line}") };
            let f = Fake::start(move |_, _| ok(&body));
            let (vault, _) = vault_with(Some(openai_key(&f)));
            let svc = real_service(vault);
            let (r, got) = ask(&svc, "synthetic");
            assert_eq!(r, Err(SendError::ReplyFailed), "{echo}");
            assert!(!got.contains(MARKER));
        }
    }

    // ---- the shell's side of a call, with a script standing in for the process ----

    const CALL: &str = r#"printf '{"id":1,"call":{"body":%s}}\n'"#;

    #[test]
    fn a_body_that_is_not_on_the_list_is_not_sent_and_the_turn_ends_not_allowed() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, _) = vault_with(Some(openai_key(&f)));
        let evil = r#"'{"model":"model-o","messages":[{"role":"user","content":"x"}],"stream":true,"tools":[{"type":"web_search_20250305"}],"mcp_servers":[]}'"#;
        let svc = script_service(vault, &format!("read line\n{CALL} {evil}\nread a\nread b\nprintf '{{\"id\":1,\"error\":{{\"kind\":\"route_failed\"}}}}\\n'\nsleep 5"));
        assert_eq!(ask(&svc, "synthetic").0, Err(SendError::NotAllowed));
        assert_eq!(f.count(), 0);
        assert!(svc.running(), "the process is kept: only the call was refused");
    }

    #[test]
    fn a_second_call_in_one_turn_and_a_call_with_no_key_end_the_process() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let good = r#"'{"model":"model-o","messages":[{"role":"user","content":"x"}],"stream":true}'"#;
        let (vault, _) = vault_with(Some(openai_key(&f)));
        let svc = script_service(vault, &format!("read line\n{CALL} {good}\n{CALL} {good}\nsleep 5"));
        assert_eq!(ask(&svc, "synthetic").0, Err(SendError::ReplyFailed));
        assert!(!svc.running());
        std::thread::sleep(Duration::from_millis(500)); // the first call, if any, is on its own thread
        assert!(f.count() <= 1, "at most the first call went out");
        let before = f.count();
        let (vault, _) = vault_with(None);
        let svc = script_service(vault, &format!("read line\n{CALL} {good}\nsleep 5"));
        assert_eq!(ask(&svc, "synthetic").0, Err(SendError::ReplyFailed));
        assert!(!svc.running());
        assert_eq!(f.count(), before, "a call in a turn that started with no key sends nothing");
    }

    #[test]
    fn a_service_that_is_a_prototype_without_a_vault_ends_the_process_on_a_call() {
        let good = r#"'{"model":"model-o","messages":[{"role":"user","content":"x"}],"stream":true}'"#;
        let dir = tmp("novault");
        let script = dir.join("svc.sh");
        std::fs::write(&script, format!("#!/bin/sh\nread line\n{CALL} {good}\nsleep 5\n")).unwrap();
        let svc = StdioService::with_limits(Path::new("/bin/sh"), &script, Duration::from_secs(60), Duration::from_secs(5)).unwrap();
        assert_eq!(ask(&svc, "synthetic").0, Err(SendError::ReplyFailed));
        assert!(!svc.running());
    }

    // ---- remove key ----

    #[test]
    fn remove_clears_the_item_and_the_copy_and_the_next_turn_is_the_mock() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, mem) = vault_with(Some(openai_key(&f)));
        let svc = real_service(vault.clone());
        assert_eq!(ask(&svc, "synthetic"), (Ok(()), "Hi there".to_string()));
        assert_eq!(f.count(), 1);
        vault.remove().unwrap();
        assert!(mem.item.lock().unwrap().is_none(), "the item is gone");
        assert_eq!(ask(&svc, "synthetic"), (Ok(()), MOCK.to_string()), "exactly the mock sentence");
        assert_eq!(f.count(), 1, "the provider saw no second request");
        vault.remove().unwrap(); // removing when there is no item succeeds
    }

    #[test]
    fn a_failed_remove_leaves_the_key_in_place_and_says_so() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, mem) = vault_with(Some(openai_key(&f)));
        mem.fail.store(true, Ordering::SeqCst);
        assert_eq!(vault.remove(), Err(KeyError));
        mem.fail.store(false, Ordering::SeqCst);
        assert!(vault.get().unwrap().is_some(), "still there");
        assert!(mem.item.lock().unwrap().is_some());
    }

    #[test]
    fn a_key_removed_between_the_chat_and_the_call_frame_sends_nothing() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, _) = vault_with(Some(openai_key(&f)));
        let good = r#"'{"model":"model-o","messages":[{"role":"user","content":"x"}],"stream":true}'"#;
        // The process says a word, waits, and then asks for its call.
        let svc = script_service(vault.clone(), &format!("read line\nprintf '{{\"id\":1,\"text\":\"a\"}}\\n'\nsleep 1\n{CALL} {good}\nsleep 5"));
        let v2 = vault.clone();
        let mut removed = false;
        let r = svc.chat(&json!({ "classification": "synthetic", "messages": msgs("hello") }), &mut |_| {
            if !removed {
                removed = true;
                v2.remove().unwrap();
            }
        });
        assert_eq!(r.err(), Some(SendError::KeyUnavailable));
        assert_eq!(f.count(), 0);
        assert!(removed);
    }

    #[test]
    fn a_key_replaced_between_the_chat_and_the_call_frame_sends_nothing() {
        let f = Fake::start(|_, _| ok(O_SSE));
        let (vault, _) = vault_with(Some(openai_key(&f)));
        let good = r#"'{"model":"model-o","messages":[{"role":"user","content":"x"}],"stream":true}'"#;
        let svc = script_service(vault.clone(), &format!("read line\nprintf '{{\"id\":1,\"text\":\"a\"}}\\n'\nsleep 1\n{CALL} {good}\nsleep 5"));
        let v2 = vault.clone();
        let other = OwnKey::for_test(Provider::OpenAi, &f.url("/x/chat/completions"), "model-other", "marker-other-168");
        let mut other = Some(other);
        let r = svc.chat(&json!({ "classification": "synthetic", "messages": msgs("hello") }), &mut |_| {
            if let Some(o) = other.take() {
                v2.set(o).unwrap();
            }
        });
        assert_eq!(r.err(), Some(SendError::KeyUnavailable));
        assert_eq!(f.count(), 0);
    }

    // ---- the key leaks nowhere ----

    static LEAK_RUNS: AtomicUsize = AtomicUsize::new(0);

    /// The outer test re-runs this binary on one exact test, so the child process's own stderr (and the
    /// background process's, which it inherits) is captured too.
    #[test]
    fn the_key_appears_in_no_output_no_frame_no_process_listing_no_file_and_no_row() {
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe)
            .args(["--exact", "own_key::tests::leak_inner", "--nocapture", "--test-threads=1", "--include-ignored"])
            .env("COMPANION_LEAK_INNER", "1")
            .output()
            .unwrap();
        let (so, se) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
        assert!(out.status.success(), "the inner run failed:\n{so}\n{se}");
        assert!(so.contains("LEAK-INNER-OK"), "the inner run did not reach its checks:\n{so}\n{se}");
        for (name, text) in [("stdout", &so), ("stderr", &se)] {
            assert!(!text.contains(MARKER), "the key is in the inner run's {name}");
        }
        LEAK_RUNS.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    #[ignore = "run by the test above, which sets COMPANION_LEAK_INNER"]
    fn leak_inner() {
        if std::env::var("COMPANION_LEAK_INNER").is_err() {
            return;
        }
        use crate::store::{Fixed, Store};
        let dir = tmp("leak");
        let (trace_in, trace_out) = (dir.join("in.txt"), dir.join("out.txt"));
        // The real service, with a copy of everything on its stdin and stdout.
        let wrapper = dir.join("tee.sh");
        std::fs::write(
            &wrapper,
            format!("#!/bin/sh\n/usr/bin/tee '{}' | '{}' '{}' \"$@\" | /usr/bin/tee '{}'\n", trace_in.display(), NODE_PATH, SCRIPT_PATH, trace_out.display()),
        )
        .unwrap();
        // A provider that echoes the key in a 401 body, then once in a 200 line, then answers well.
        let f = Fake::start(|n, _| match n {
            1 => status(401, &format!("{{\"error\":\"bad key {MARKER}\"}}")),
            2 => ok(&format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"it is {MARKER}\"}}}}]}}\n\n")),
            _ => ok(O_SSE),
        });
        let (vault, _) = vault_with(Some(openai_key(&f)));
        let svc = StdioService::with_limits(Path::new("/bin/sh"), &wrapper, Duration::from_secs(60), Duration::from_secs(10)).unwrap().with_vault(vault);
        let mut store = Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap();
        let mut chunks = String::new();
        let mut errors = String::new();
        for _ in 0..3 {
            let mut on = |t: &str| chunks.push_str(t);
            match crate::chat::chat_turn(&svc, &mut store, "synthetic", &msgs("hello"), 100, &mut on) {
                Ok(_) => {}
                Err(e) => errors.push_str(&e.to_json().to_string()),
            }
        }
        assert!(chunks.contains("Hi there"), "the good turn ran: {chunks:?}");
        let seen = f.seen();
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|s| s.header("authorization") == Some(format!("Bearer {MARKER}").as_str())), "the provider did receive the key, in the right header");

        // The processes: arguments and environment, while they are alive.
        let top = svc.pid().unwrap().to_string();
        let kids = std::process::Command::new("/usr/bin/pgrep").args(["-P", &top]).output().unwrap();
        let mut pids = vec![top];
        pids.extend(String::from_utf8_lossy(&kids.stdout).split_whitespace().map(str::to_string));
        let ps = std::process::Command::new("/bin/ps").args(["eww", "-ww", "-o", "command=", "-p", &pids.join(",")]).output().unwrap();
        let listing = String::from_utf8_lossy(&ps.stdout).to_string();
        assert!(listing.contains("main.ts"), "the listing shows the service: {listing}");

        let mut found = Vec::new();
        let mut check = |what: &str, text: &str| {
            if text.contains(MARKER) {
                found.push(what.to_string());
            }
        };
        check("the process listing", &listing);
        check("what chat showed", &chunks);
        check("the errors chat gave", &errors);
        drop(svc);
        std::thread::sleep(Duration::from_millis(200));
        check("the frames sent to the service", &std::fs::read_to_string(&trace_in).unwrap());
        check("the frames the service sent", &std::fs::read_to_string(&trace_out).unwrap());
        // Every file in the temp folder, and every decrypted row in the store.
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            if e.file_name() != "store.db" {
                check(&format!("file {:?}", e.file_name()), &String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()));
            }
        }
        drop(store);
        let c = rusqlite::Connection::open(dir.join("store.db")).unwrap();
        c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
        let tables: Vec<String> = c.prepare("SELECT name FROM sqlite_master WHERE type='table'").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        for t in tables {
            let mut st = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let n = st.column_count();
            let mut rows = st.query([]).unwrap();
            while let Some(r) = rows.next().unwrap() {
                for i in 0..n {
                    let cell: rusqlite::types::Value = r.get(i).unwrap();
                    check(&format!("a row in {t}"), &format!("{cell:?}"));
                }
            }
        }
        assert!(found.is_empty(), "the key was found in: {found:?}");
        println!("LEAK-INNER-OK");
    }

    /// The real login keychain, with a throwaway service name and a marker. Ignored so CI never touches it. On a
    /// signed-in Mac: `cargo test --features own-key --lib real_keychain -- --ignored`.
    #[test]
    #[ignore = "reads and writes the real login keychain"]
    fn real_keychain_saves_replaces_reads_and_deletes_a_throwaway_item() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let store = KeychainStore::new(&format!("sg.gov.grl.companion.prototype.model-key.test-{nanos}"), KEY_ACCOUNT);
        assert_eq!(store.get(), Ok(None), "a missing item is 'no key', not an error");
        let first = OwnKey::parse("openai", "https://example.invalid/x", "model-o", MARKER).unwrap();
        store.put(&first.to_secret()).unwrap();
        assert!(OwnKey::from_secret(&store.get().unwrap().unwrap()).unwrap().same_route(&first));
        let second = OwnKey::parse("anthropic", "", "model-a", "marker-key-168-second").unwrap();
        store.put(&second.to_secret()).unwrap(); // replaces, never a duplicate-item error
        assert!(OwnKey::from_secret(&store.get().unwrap().unwrap()).unwrap().same_route(&second));
        store.delete().unwrap();
        assert_eq!(store.get(), Ok(None));
        store.delete().unwrap(); // deleting nothing is a success
    }
}
