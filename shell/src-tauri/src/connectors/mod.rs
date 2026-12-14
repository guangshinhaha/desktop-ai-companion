//! Connections to Google accounts (#173, decision 0017). Prototype build only. Sign-in, the work-off rule,
//! blocked domains, disconnect and the orphan sweep. The shell relay that sends Google requests, and token
//! refresh, are #268 (`relay`). Nothing here prints, and no error carries a provider's reply or a token.

#[cfg(not(feature = "no-keychain"))]
pub mod native;
pub mod oauth;
#[cfg(not(feature = "no-keychain"))]
pub mod gmail;
pub mod meeting_notes;
#[cfg(not(feature = "no-keychain"))]
pub mod calendar;
#[cfg(not(feature = "no-keychain"))]
pub mod tasks;
#[cfg(not(feature = "no-keychain"))]
pub mod relay;
pub mod vault;

use crate::store::{Label, Store};
use std::fmt;
use std::time::Duration;
use vault::{Secret, TokenVault};

/// A provider's four URLs.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub userinfo: String,
    pub revoke: String,
}

impl Endpoints {
    /// Google. Not compiled into a `no-keychain` build, so that build has no Google sign-in at all.
    #[cfg(not(feature = "no-keychain"))]
    pub fn google() -> Endpoints {
        Endpoints {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            userinfo: "https://openidconnect.googleapis.com/v1/userinfo".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
        }
    }
}

/// Whether this build can sign in to Google: the endpoints and the keychain vault are both compiled in.
pub const fn google_sign_in_built() -> bool {
    cfg!(not(feature = "no-keychain"))
}

/// The OAuth client the user typed in. No `Debug` value.
pub struct Client {
    pub id: String,
    pub secret: String,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Client(..)")
    }
}

/// The scopes this issue asks for: who the account is, and nothing else. Mail, calendar and tasks come
/// with #174, #176 and #177.
pub const SIGN_IN_SCOPES: &str = "openid email";

/// Read-only mail, for the follow-up sync (#174). Asked for only when the user turns mail on: Google's
/// installed-app flow has no incremental grant, so mail means a sign-in with this scope in the set.
pub const GMAIL_SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";

/// What a sign-in with mail turned on asks for.
pub const MAIL_SIGN_IN_SCOPES: &str = "openid email https://www.googleapis.com/auth/gmail.readonly";

/// Read-only calendar events, for the meetings view (#176). Asked for only when the user turns the calendar on.
pub const CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events.readonly";

/// What a sign-in with the calendar turned on asks for.
pub const CALENDAR_SIGN_IN_SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.events.readonly";

/// What a sign-in with both turned on asks for.
pub const MAIL_CALENDAR_SIGN_IN_SCOPES: &str =
    "openid email https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/calendar.events.readonly";

/// Read and change tasks, for the two-way sync (#177). Google offers no narrower scope that can edit: this one can
/// also delete, so the shell's relay refuses a delete that carries no approval (decision 0017 section 5.3).
/// Asked for only when the user turns Google Tasks on.
pub const TASKS_SCOPE: &str = "https://www.googleapis.com/auth/tasks";

/// The scope set for what the user turned on. Only these eight strings exist, so the page cannot name a scope.
pub fn sign_in_scopes(mail: bool, calendar: bool, tasks: bool) -> &'static str {
    match (mail, calendar, tasks) {
        (false, false, false) => SIGN_IN_SCOPES,
        (true, false, false) => MAIL_SIGN_IN_SCOPES,
        (false, true, false) => CALENDAR_SIGN_IN_SCOPES,
        (true, true, false) => MAIL_CALENDAR_SIGN_IN_SCOPES,
        (false, false, true) => "openid email https://www.googleapis.com/auth/tasks",
        (true, false, true) => "openid email https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/tasks",
        (false, true, true) => "openid email https://www.googleapis.com/auth/calendar.events.readonly https://www.googleapis.com/auth/tasks",
        (true, true, true) => {
            "openid email https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/calendar.events.readonly https://www.googleapis.com/auth/tasks"
        }
    }
}

/// Why a sign-in or disconnect did not finish. Words only: never a provider's reply, an address or a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectError {
    Cancelled,
    TimedOut,
    Browser,
    /// The provider said no, or could not be reached, at the named step.
    Provider(&'static str),
    BlockedDomain,
    Unverified,
    AlreadyConnected,
    Store,
    Vault,
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::Cancelled => f.write_str("Sign-in was cancelled."),
            ConnectError::TimedOut => f.write_str("Sign-in took too long."),
            ConnectError::Browser => f.write_str("The browser could not be opened."),
            ConnectError::Provider(step) => write!(f, "Google did not accept the {step} request."),
            ConnectError::BlockedDomain => f.write_str("That account is not allowed here."),
            ConnectError::Unverified => f.write_str("That account's address is not verified."),
            ConnectError::AlreadyConnected => f.write_str("Already connected."),
            ConnectError::Store => f.write_str("The account could not be saved."),
            ConnectError::Vault => f.write_str("The sign-in could not be kept safely."),
        }
    }
}
impl std::error::Error for ConnectError {}

impl ConnectError {
    /// The word the web view reads.
    pub fn kind(self) -> &'static str {
        match self {
            ConnectError::Cancelled => "cancelled",
            ConnectError::TimedOut => "timed_out",
            ConnectError::Browser => "browser",
            ConnectError::Provider(_) => "provider",
            ConnectError::BlockedDomain => "blocked_domain",
            ConnectError::Unverified => "unverified",
            ConnectError::AlreadyConnected => "already_connected",
            ConnectError::Store => "store",
            ConnectError::Vault => "vault",
        }
    }
}

fn agent(url: &str) -> ureq::Agent {
    // No redirects on any provider call (decision 0017 section 5.3). Plain http is only ever this machine
    // (the fake provider), so it connects directly; https follows the proxy settings.
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .proxy(if url.starts_with("https:") { ureq::Proxy::try_from_env() } else { None })
        .build()
        .into()
}

fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

fn post_form(url: &str, pairs: &[(&str, &str)]) -> Option<(u16, String)> {
    let mut resp = agent(url)
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .send(form(pairs).as_bytes())
        .ok()?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().with_config().limit(64 * 1024).read_to_string().unwrap_or_default();
    Some((status, text))
}

/// Asks the provider to end a grant. True only when it said so.
fn revoke(ep: &Endpoints, token: &str) -> bool {
    matches!(post_form(&ep.revoke, &[("token", token)]), Some((200, _)))
}

/// A connection id: `c` and 32 hex from the OS.
pub fn new_connection_id() -> Result<String, ConnectError> {
    oauth::random_bytes(16).map(|b| format!("c{}", oauth::hex(&b))).map_err(|_| ConnectError::Store)
}

/// Whether an address must be refused, whatever its label (decision 0017 section 2): the fixed `gov.sg` and
/// `edu.sg` and their subdomains, and the user's own list (exact or subdomain). The domain is lower-cased, one
/// trailing dot is dropped, and anything but ASCII letters, digits, `-` and `.` is refused, so no look-alike or
/// punycode trick gets through.
pub fn blocked(address: &str, user_list: &[String]) -> bool {
    let Some((_, domain)) = address.rsplit_once('@') else { return true };
    let domain = domain.to_lowercase();
    let domain = domain.strip_suffix('.').unwrap_or(&domain);
    if domain.is_empty() || !domain.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.') {
        return true;
    }
    if domain.split('.').any(str::is_empty) {
        return true;
    }
    let within = |suffix: &str| domain == suffix || domain.ends_with(&format!(".{suffix}"));
    if within("gov.sg") || within("edu.sg") {
        return true;
    }
    user_list.iter().any(|d| {
        let d = d.trim().trim_start_matches('@').trim_end_matches('.').to_lowercase();
        !d.is_empty() && within(&d)
    })
}

/// What a finished sign-in leaves behind. No token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    pub id: String,
    pub label: Label,
    pub enabled: bool,
}

fn json_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string)
}

/// One sign-in, from the browser to a stored account.
///
/// `open_browser` gets the sign-in URL and returns whether it opened; `client` is what the user typed.
/// The access token lives only in this function. A blocked or unverified address has its grant revoked and
/// nothing stored; an address already connected is refused without a revoke, because revoking would end the
/// existing grant too (decision 0017 section 6.3). The vault is written first and the row second, and the
/// vault item goes again if the row fails; a crash between them leaves an orphan that `sweep_orphans` removes.
pub fn sign_in(
    store: &mut Store,
    vault: &dyn TokenVault,
    ep: &Endpoints,
    client: &Client,
    label: Label,
    open_browser: &dyn Fn(&str) -> bool,
    deadline: Duration,
    now: i64,
) -> Result<SignedIn, ConnectError> {
    sign_in_with(store, vault, ep, client, label, SIGN_IN_SCOPES, open_browser, deadline, now)
}

/// [`sign_in`] asking for `scopes`: [`SIGN_IN_SCOPES`] or [`MAIL_SIGN_IN_SCOPES`], nothing the caller types.
pub fn sign_in_with(
    store: &mut Store,
    vault: &dyn TokenVault,
    ep: &Endpoints,
    client: &Client,
    label: Label,
    scopes: &str,
    open_browser: &dyn Fn(&str) -> bool,
    deadline: Duration,
    now: i64,
) -> Result<SignedIn, ConnectError> {
    let (challenge, verifier, state) = oauth::pkce().map_err(|_| ConnectError::Store)?;
    let listener = oauth::bind().map_err(|_| ConnectError::Browser)?;
    let redirect_uri = format!("http://127.0.0.1:{}", listener.port());
    let auth_url = url::Url::parse_with_params(
        &ep.auth,
        &[
            ("client_id", client.id.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("response_type", "code"),
            ("scope", scopes),
            ("state", state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )
    .map_err(|_| ConnectError::Browser)?;
    if !open_browser(auth_url.as_str()) {
        return Err(ConnectError::Browser);
    }
    let code = match listener.wait(&state, deadline) {
        Ok(oauth::Redirect::Code(c)) => c,
        Ok(oauth::Redirect::Cancelled) => return Err(ConnectError::Cancelled),
        Err(oauth::WaitError::Timeout) => return Err(ConnectError::TimedOut),
        Err(oauth::WaitError::Failed) => return Err(ConnectError::Browser),
    };

    let (status, body) = post_form(
        &ep.token,
        &[
            ("code", code.as_str()),
            ("client_id", client.id.as_str()),
            ("client_secret", client.secret.as_str()),
            ("code_verifier", verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri.as_str()),
        ],
    )
    .ok_or(ConnectError::Provider("sign-in"))?;
    let reply: serde_json::Value = serde_json::from_str(&body).map_err(|_| ConnectError::Provider("sign-in"))?;
    if status != 200 {
        return Err(ConnectError::Provider("sign-in"));
    }
    let access = json_str(&reply, "access_token").ok_or(ConnectError::Provider("sign-in"))?;
    let refresh = json_str(&reply, "refresh_token");
    // What the user actually granted: they can untick scopes on the consent screen.
    let scopes = json_str(&reply, "scope").unwrap_or_default();
    // Whatever happens next, a grant we will not keep is ended with the provider.
    let end_grant = || {
        revoke(ep, refresh.as_deref().unwrap_or(&access));
    };
    let Some(refresh) = refresh.clone() else {
        end_grant();
        return Err(ConnectError::Provider("sign-in"));
    };

    let info = {
        let mut resp = agent(&ep.userinfo).get(&ep.userinfo).header("authorization", &format!("Bearer {access}")).call().ok();
        let status = resp.as_ref().map(|r| r.status().as_u16());
        let text = resp.as_mut().map(|r| r.body_mut().with_config().limit(64 * 1024).read_to_string().unwrap_or_default());
        match (status, text) {
            (Some(200), Some(t)) => serde_json::from_str::<serde_json::Value>(&t).ok(),
            _ => None,
        }
    };
    let Some(info) = info else {
        end_grant();
        return Err(ConnectError::Provider("account"));
    };
    let address = json_str(&info, "email").map(|a| a.to_lowercase());
    let verified = info.get("email_verified").and_then(|v| v.as_bool()) == Some(true);
    let Some(address) = address.filter(|_| verified) else {
        end_grant();
        store.record_refusal("google", "unverified", now).map_err(|_| ConnectError::Store)?;
        return Err(ConnectError::Unverified);
    };
    let user_list = match store.blocked_domains() {
        Ok(l) => l,
        Err(_) => {
            end_grant();
            return Err(ConnectError::Store);
        }
    };
    if blocked(&address, &user_list) {
        end_grant();
        store.record_refusal("google", "blocked_domain", now).map_err(|_| ConnectError::Store)?;
        return Err(ConnectError::BlockedDomain);
    }
    let exists = match store.connection_exists("google", &address) {
        Ok(e) => e,
        Err(_) => {
            end_grant();
            return Err(ConnectError::Store);
        }
    };
    if exists {
        store.record_refusal("google", "already_connected", now).map_err(|_| ConnectError::Store)?;
        return Err(ConnectError::AlreadyConnected);
    }

    let Ok(id) = new_connection_id() else {
        end_grant();
        return Err(ConnectError::Store);
    };
    let secret = Secret { refresh_token: refresh, client_id: client.id.clone(), client_secret: client.secret.clone(), scopes: scopes.clone() };
    if vault.add(&id, &secret).is_err() {
        // The refresh token is dropped on return, so this is the last chance to end the grant.
        end_grant();
        return Err(ConnectError::Vault);
    }
    if store.add_connection(&id, "google", &address, label, &scopes, now).is_err() {
        let _ = vault.delete(&id);
        end_grant();
        return Err(ConnectError::Store);
    }
    Ok(SignedIn { id, label, enabled: label == Label::Personal })
}

/// What a disconnect did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disconnected {
    pub items: usize,
    /// The provider confirmed the grant is ended. False sends the user to remove access by hand.
    pub revoked: bool,
}

/// Ends a connection in this order (decision 0017 section 6.1): revoke at the provider (a failure is
/// recorded, not fatal), then one store transaction for the row and what came from it, then the vault item.
/// A crash after the transaction leaves only a vault orphan, which `sweep_orphans` removes.
pub fn disconnect(store: &mut Store, vault: &dyn TokenVault, ep: &Endpoints, id: &str, now: i64) -> Result<Disconnected, ConnectError> {
    let revoked = match vault.get(id) {
        Ok(Some(secret)) => revoke(ep, &secret.refresh_token),
        _ => false,
    };
    let items = store.remove_connection(id, revoked, now).map_err(|_| ConnectError::Store)?;
    let _ = vault.delete(id);
    Ok(Disconnected { items, revoked })
}

/// At launch: vault items with no connection row (a crash between the vault write and the row, or a
/// disconnect that died before its vault delete) are revoked, best effort, and deleted. It does nothing if
/// the store cannot be read, so a store failure never wipes live tokens. Returns how many it removed.
pub fn sweep_orphans(store: &Store, vault: &dyn TokenVault, ep: &Endpoints) -> usize {
    let Ok(rows) = store.connections() else { return 0 };
    let Ok(ids) = vault.ids() else { return 0 };
    let mut removed = 0;
    for id in ids.iter().filter(|id| !rows.iter().any(|c| &c.id == *id)) {
        if let Ok(Some(secret)) = vault.get(id) {
            revoke(ep, &secret.refresh_token);
        }
        if vault.delete(id).is_ok() {
            removed += 1;
        }
    }
    removed
}
