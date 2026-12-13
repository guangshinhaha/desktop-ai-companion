//! The public feed (#181, TD 2D). Prototype build only. The shell reads RSS 2.0 and Atom feeds the user
//! chose, cleans every field, and hands entries to the store as `update` items. A feed is untrusted text:
//! it is never run as instructions, never given a tool, and its markup is stripped here. Article titles,
//! links and excerpts are personal data: no error here carries one, and nothing here logs a value.

use crate::store::Entry;
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use time::format_description::well_known::{Rfc2822, Rfc3339};
use time::OffsetDateTime;
use url::Url;

pub const TITLE_CHARS: usize = 200;
pub const EXCERPT_CHARS: usize = 500;
const LINK_CHARS: usize = 2048;
/// Entries read from one feed. A feed that lists more is read as far as this.
const MAX_ENTRIES: usize = 200;

/// A feed that could not be read. The words are plain; none holds a title, link or body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedError {
    /// Not UTF-8, not well-formed XML, or not an RSS or Atom feed.
    Unreadable,
}

impl FeedError {
    pub fn plain(self) -> &'static str {
        "That address did not give a feed this app can read."
    }
}

/// One feed, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// The feed's own title, cleaned, if it has one.
    pub title: Option<String>,
    pub entries: Vec<Entry>,
}

/// Plain text from a field that may hold markup: tags stripped (the contents of `script` and `style` go
/// too), HTML entities decoded once (after the tags, so a decoded `<` is only text), control, invisible and direction-changing characters removed, spaces collapsed, then cut to `max`
/// characters.
pub fn clean(raw: &str, max: usize) -> String {
    let stripped = decode_entities(&strip_tags(raw));
    let mut out = String::new();
    let mut gap = false;
    for c in stripped.chars() {
        if c.is_whitespace() || c.is_control() && matches!(c, '\t' | '\n' | '\r') {
            gap = true;
            continue;
        }
        if c.is_control() || crate::chat::is_invisible(c) {
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(c);
        if out.chars().count() >= max {
            break;
        }
    }
    out.chars().take(max).collect()
}

/// Decodes HTML character references once: numeric ones and the common named ones. An unknown name, or
/// text that is not a reference, stays as written. What it decodes is not read again, and it runs after
/// [`strip_tags`], so a decoded `<` is only text.
fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let decoded = tail.as_bytes().iter().take(11).position(|&b| b == b';').and_then(|end| {
            let name = &tail[..end];
            let c = if let Some(num) = name.strip_prefix('#') {
                let code = match num.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => num.parse::<u32>().ok(),
                };
                code.and_then(char::from_u32)
            } else {
                named_entity(name)
            };
            c.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "euro" => '€',
        "pound" => '£',
        _ => return None,
    })
}

/// Removes `<...>` tags, comments and the contents of `script` and `style`. A `<` that does not start a tag
/// stays. An unterminated tag drops the rest of the text.
fn strip_tags(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        let Some(rel) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..rel]);
        let at = i + rel;
        let next = raw[at + 1..].chars().next();
        if !next.is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            out.push('<');
            i = at + 1;
            continue;
        }
        if lower[at..].starts_with("<!--") {
            match lower[at + 4..].find("-->") {
                Some(end) => i = at + 4 + end + 3,
                None => break,
            }
            out.push(' ');
            continue;
        }
        let Some(close) = raw[at..].find('>') else { break };
        let name: String = lower[at + 1..]
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        i = at + close + 1;
        if matches!(name.as_str(), "script" | "style") && !lower[at + 1..].starts_with('/') {
            let end_tag = format!("</{name}");
            match lower[i..].find(&end_tag) {
                Some(end) => match raw[i + end..].find('>') {
                    Some(gt) => i += end + gt + 1,
                    None => break,
                },
                None => break,
            }
        }
        out.push(' ');
    }
    out
}

/// The address of an entry, or `None` unless it is http or https, at most 2,048 characters, with no user
/// name or password.
fn link_ok(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.chars().count() > LINK_CHARS {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let ok = matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none();
    // The parsed address's own string: line breaks and direction-changing characters are removed or escaped, and a
    // look-alike host is shown in its punycode form. Keep a raw feed string and it could write past the quote in a discussion.
    ok.then(|| url.to_string())
}

/// RSS dates are RFC 2822, Atom dates RFC 3339. Feeds also write `UTC`, `UT` or `Z` for the zone, a bare
/// `YYYY-MM-DD`, or an offset like `+0800`; those are read too. Anything else is no date.
fn date_of(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let read = |s: &str| {
        OffsetDateTime::parse(s, &Rfc3339).or_else(|_| OffsetDateTime::parse(s, &Rfc2822)).ok().map(OffsetDateTime::unix_timestamp)
    };
    if let Some(t) = read(raw) {
        return Some(t);
    }
    for zone in [" UTC", " UT", " Z"] {
        if let Some(head) = raw.strip_suffix(zone) {
            return read(&format!("{head} +0000"));
        }
    }
    let b = raw.as_bytes();
    if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
        return read(&format!("{raw}T00:00:00Z"));
    }
    // An RFC 3339 time whose offset has no colon: 2020-12-08T10:00:00+0800.
    let n = raw.len();
    if n > 5 && (raw.as_bytes()[n - 5] == b'+' || raw.as_bytes()[n - 5] == b'-') && raw[n - 4..].bytes().all(|c| c.is_ascii_digit()) && raw.contains('T') {
        return read(&format!("{}:{}", &raw[..n - 2], &raw[n - 2..]));
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Rss,
    Atom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Title,
    Link,
    Published,
    Updated,
    Summary,
    Content,
}

#[derive(Default)]
struct Draft {
    title: String,
    link: Option<String>,
    atom_link: Option<String>,
    published: Option<String>,
    updated: Option<String>,
    summary: String,
    content: String,
}

impl Draft {
    fn finish(self, format: Format) -> Option<Entry> {
        let link = match format {
            Format::Rss => self.link.or(self.atom_link),
            Format::Atom => self.atom_link.or(self.link),
        };
        let url = link_ok(&link?)?;
        let title = clean(&self.title, TITLE_CHARS);
        if title.is_empty() {
            return None;
        }
        let excerpt = clean(if self.summary.trim().is_empty() { &self.content } else { &self.summary }, EXCERPT_CHARS);
        let published = self.published.as_deref().and_then(date_of).or_else(|| self.updated.as_deref().and_then(date_of));
        Some(Entry { url, title, excerpt, published })
    }
}

/// Appends one entity reference's text. Only the five XML entities, numeric ones and `nbsp` resolve; any
/// other is dropped, and the DOCTYPE is never read, so no feed can define one.
fn resolve(name: &str, into: &mut String) {
    if name.starts_with('#') {
        let r = quick_xml::events::BytesRef::new(name);
        if let Ok(Some(c)) = r.resolve_char_ref() {
            into.push(c);
        }
        return;
    }
    match name {
        "lt" => into.push('<'),
        "gt" => into.push('>'),
        "amp" => into.push('&'),
        "quot" => into.push('"'),
        "apos" => into.push('\''),
        "nbsp" => into.push(' '),
        _ => {}
    }
}

/// Reads an RSS 2.0 or Atom 1.0 feed. UTF-8 only: anything else, malformed XML, or another root element is
/// a plain refusal.
pub fn parse(bytes: &[u8]) -> Result<Parsed, FeedError> {
    let text = std::str::from_utf8(bytes).map_err(|_| FeedError::Unreadable)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader::from_str(text);
    let mut depth = 0usize;
    let mut format: Option<Format> = None;
    // Depth of the open `item` or `entry`, and of the open field inside it (or the feed's own title).
    let mut entry_depth: Option<usize> = None;
    let mut field: Option<(Field, usize)> = None;
    let mut feed_title_open: Option<usize> = None;
    let mut buffer = String::new();
    let mut draft = Draft::default();
    let mut feed_title = String::new();
    let mut entries: Vec<Entry> = Vec::new();
    let unreadable = |_| FeedError::Unreadable;

    loop {
        let event = reader.read_event().map_err(unreadable)?;
        match &event {
            Event::Decl(d) => {
                if let Some(Ok(e)) = d.encoding() {
                    if !e.eq_ignore_ascii_case("utf-8") {
                        return Err(FeedError::Unreadable);
                    }
                }
            }
            Event::Start(e) | Event::Empty(e) => {
                let empty = matches!(event, Event::Empty(_));
                let raw_name = e.name();
                let name: &str = raw_name.as_ref();
                let local = name.rsplit(':').next().unwrap_or(name);
                let prefixed = name.contains(':');
                depth += 1;
                if depth == 1 {
                    format = match local {
                        "rss" => Some(Format::Rss),
                        "feed" => Some(Format::Atom),
                        _ => return Err(FeedError::Unreadable),
                    };
                }
                let fmt = format.ok_or(FeedError::Unreadable)?;
                let item_name = match fmt {
                    Format::Rss => "item",
                    Format::Atom => "entry",
                };
                if entry_depth.is_none() && local == item_name && (fmt == Format::Atom || !prefixed) {
                    entry_depth = Some(depth);
                    draft = Draft::default();
                } else if let Some(ed) = entry_depth.filter(|ed| depth == ed + 1 && field.is_none()) {
                    let _ = ed;
                    let kind = match (fmt, local, prefixed) {
                        (_, "title", false) | (Format::Atom, "title", true) => Some(Field::Title),
                        (Format::Rss, "link", false) => Some(Field::Link),
                        (Format::Rss, "pubDate", false) => Some(Field::Published),
                        (Format::Rss, "description", false) => Some(Field::Summary),
                        (Format::Atom, "published", _) => Some(Field::Published),
                        (Format::Atom, "updated", _) => Some(Field::Updated),
                        (Format::Atom, "summary", _) => Some(Field::Summary),
                        (Format::Atom, "content", _) => Some(Field::Content),
                        _ => None,
                    };
                    if local == "link" && (fmt == Format::Atom || prefixed) {
                        let mut rel_ok = true;
                        let mut href = None;
                        for a in e.attributes().flatten() {
                            let key = a.key.as_ref();
                            if key == "rel" {
                                let v = a.normalized_value(XmlVersion::Implicit1_0).unwrap_or_default();
                                rel_ok = v.is_empty() || v == "alternate";
                            } else if key == "href" {
                                href = a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned());
                            }
                        }
                        if rel_ok && draft.atom_link.is_none() {
                            draft.atom_link = href;
                        }
                    } else if let Some(k) = kind {
                        if !empty {
                            field = Some((k, depth));
                            buffer.clear();
                        }
                    }
                } else if entry_depth.is_none() && depth == 2 && local == "title" && !prefixed && fmt == Format::Atom {
                    feed_title_open = (!empty).then_some(depth);
                    buffer.clear();
                } else if entry_depth.is_none() && fmt == Format::Rss && depth == 3 && local == "title" && !prefixed {
                    feed_title_open = (!empty).then_some(depth);
                    buffer.clear();
                }
                if empty {
                    depth -= 1;
                }
            }
            Event::End(_) => {
                if let Some((k, d)) = field {
                    if d == depth {
                        let taken = std::mem::take(&mut buffer);
                        match k {
                            Field::Title => draft.title = taken,
                            Field::Link => draft.link = Some(taken),
                            Field::Published => draft.published = Some(taken),
                            Field::Updated => draft.updated = Some(taken),
                            Field::Summary => draft.summary = taken,
                            Field::Content => draft.content = taken,
                        }
                        field = None;
                    }
                } else if feed_title_open == Some(depth) {
                    feed_title = std::mem::take(&mut buffer);
                    feed_title_open = None;
                }
                if entry_depth == Some(depth) {
                    entry_depth = None;
                    if entries.len() < MAX_ENTRIES {
                        if let Some(entry) = std::mem::take(&mut draft).finish(format.ok_or(FeedError::Unreadable)?) {
                            entries.push(entry);
                        }
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Event::Text(t) => {
                if field.is_some() || feed_title_open.is_some() {
                    buffer.push_str(t);
                }
            }
            Event::CData(c) => {
                if field.is_some() || feed_title_open.is_some() {
                    buffer.push_str(c);
                }
            }
            Event::GeneralRef(r) => {
                if field.is_some() || feed_title_open.is_some() {
                    resolve(r, &mut buffer);
                }
            }
            // A DOCTYPE is never read; comments and processing instructions carry nothing we use.
            Event::DocType(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::Eof => break,
        }
        if buffer.len() > 1_000_000 {
            return Err(FeedError::Unreadable);
        }
    }
    if format.is_none() || depth != 0 {
        return Err(FeedError::Unreadable);
    }
    let title = Some(clean(&feed_title, TITLE_CHARS)).filter(|t| !t.is_empty());
    Ok(Parsed { title, entries })
}

// ---- Fetching only public https addresses (#181) ----

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

/// Redirects followed by hand. A fourth is refused.
pub const MAX_REDIRECTS: usize = 3;
/// The most a feed may be, in bytes.
pub const MAX_BODY: u64 = 2 * 1024 * 1024;
/// The whole request, connect to last byte.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// A fetch that did not give a feed. The words never name an address, title or body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    /// The address is not one this app will fetch.
    NotAllowed,
    /// Nothing answered, or it answered too slowly.
    Unreachable,
    /// The site's certificate was not trusted by this Mac.
    Certificate,
    TooBig,
    TooManyRedirects,
    /// The site answered with something other than a feed.
    BadStatus,
}

impl FetchError {
    pub fn plain(self) -> &'static str {
        match self {
            FetchError::NotAllowed => "That address is not one this app will fetch. Use a public https address.",
            FetchError::Unreachable => "That address did not answer in time.",
            FetchError::Certificate => "This Mac does not trust that site's certificate, so the feed was not read.",
            FetchError::TooBig => "That feed is too big to read.",
            FetchError::TooManyRedirects => "That address sent the app around too many times.",
            FetchError::BadStatus => "That address did not give a feed.",
        }
    }
}

/// What a getter brings back for one request. It never follows a redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Whether an IPv4 address is one anybody on the internet could own: not loopback, private, link-local,
/// 100.64.0.0/10, unspecified, multicast, broadcast, reserved or documentation.
fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || a >= 240
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19)))
}

/// Whether an IPv6 address is public, including one that carries an IPv4 address (mapped, compatible,
/// NAT64 and 6to4), which must be public too.
fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let embedded = |hi: u16, lo: u16| Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    if s[..6] == [0, 0, 0, 0, 0, 0] {
        // `::` and `::1`, and the old IPv4-compatible form.
        return false;
    }
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return public_v4(embedded(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        return public_v4(embedded(s[1], s[2]));
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00 // unique local
        || (s[0] & 0xffc0) == 0xfe80 // link-local
        || (s[0] & 0xffc0) == 0xfec0 // old site-local
        || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
        || (s[0] == 0x2001 && s[1] == 0) // Teredo
        || s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0) // discard-only
}

/// Whether anybody on the internet could own `ip`.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}

/// The checks made before every request, redirects included: https, no user name or password, and a host
/// that is a name with a dot in it, not an IP address, `localhost`, `.local` or `.internal`. Whether the name
/// resolves to a public address is checked inside the connection (see [`http_get`]).
pub fn check_url(url: &Url) -> Result<(), FetchError> {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err(FetchError::NotAllowed);
    }
    let Some(url::Host::Domain(host)) = url.host() else { return Err(FetchError::NotAllowed) };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let reserved = host == "localhost"
        || [".localhost", ".local", ".internal", ".localdomain", ".home.arpa"].iter().any(|s| host.ends_with(s));
    if !host.contains('.') || reserved || host.starts_with('.') || host.contains("..") {
        return Err(FetchError::NotAllowed);
    }
    Ok(())
}

/// Fetches `url` through `get`, which does one request and never follows a redirect. Every address,
/// including each redirect's, is checked first. Returns the body of the first 2xx answer.
pub fn fetch(url: &str, get: &dyn Fn(&Url) -> Result<Response, FetchError>) -> Result<Vec<u8>, FetchError> {
    let mut current = Url::parse(url.trim()).map_err(|_| FetchError::NotAllowed)?;
    for hop in 0..=MAX_REDIRECTS {
        check_url(&current)?;
        let response = get(&current)?;
        match response.status {
            200..=299 => return Ok(response.body),
            301 | 302 | 303 | 307 | 308 => {
                if hop == MAX_REDIRECTS {
                    return Err(FetchError::TooManyRedirects);
                }
                let location = response.location.ok_or(FetchError::BadStatus)?;
                current = current.join(&location).map_err(|_| FetchError::NotAllowed)?;
            }
            _ => return Err(FetchError::BadStatus),
        }
    }
    Err(FetchError::TooManyRedirects)
}

/// What the real getter may do. The shell uses [`GetterConfig::default`]; a test points it at a server on
/// this machine by turning the two checks off.
#[derive(Debug, Clone, Copy)]
pub struct GetterConfig {
    pub https_only: bool,
    /// Fail the connection unless every address the name resolves to is public.
    pub public_only: bool,
    pub timeout: Duration,
    pub max_body: u64,
}

impl Default for GetterConfig {
    fn default() -> Self {
        GetterConfig { https_only: true, public_only: true, timeout: TIMEOUT, max_body: MAX_BODY }
    }
}

/// A resolver that does the system's lookup and then, if asked, refuses any answer that holds an address
/// that is not public. The check sits inside the connection, so a name cannot resolve to one address for
/// the check and another for the request.
#[derive(Debug)]
struct PublicResolver {
    public_only: bool,
}

impl ureq::unversioned::resolver::Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let found = ureq::unversioned::resolver::DefaultResolver::default().resolve(uri, config, timeout)?;
        if self.public_only && found.iter().any(|a| !public_ip(a.ip())) {
            return Err(ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "not a public address")));
        }
        Ok(found)
    }
}

/// The real getter: one `GET`, no redirect followed, no proxy, no cookies, the library's own user agent, a
/// body cap and a total timeout.
pub fn http_get(cfg: GetterConfig) -> impl Fn(&Url) -> Result<Response, FetchError> {
    let config = ureq::config::Config::builder()
        .https_only(cfg.https_only)
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        // The Mac's own certificate store, so a network that re-signs TLS (and a Mac that trusts it) works.
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .timeout_global(Some(cfg.timeout))
        .build();
    let agent = ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        PublicResolver { public_only: cfg.public_only },
    );
    move |url: &Url| {
        let mut resp = agent.get(url.as_str()).call().map_err(|e| match e {
            ureq::Error::Rustls(_) | ureq::Error::Tls(_) | ureq::Error::Pem(_) => FetchError::Certificate,
            ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::InvalidData && io.to_string().contains("invalid peer certificate") => {
                FetchError::Certificate
            }
            _ => FetchError::Unreachable,
        })?;
        let status = resp.status().as_u16();
        let location = resp.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string);
        if !(200..=299).contains(&status) {
            return Ok(Response { status, location, body: Vec::new() });
        }
        let body = resp.body_mut().with_config().limit(cfg.max_body).read_to_vec().map_err(|e| match e {
            ureq::Error::BodyExceedsLimit(_) => FetchError::TooBig,
            _ => FetchError::Unreachable,
        })?;
        Ok(Response { status, location, body })
    }
}

// ---- What the Feed view asks of the shell (#181) ----

use crate::rules::Zone;
use crate::store::{Action, ItemEvent, Kind, Source, State, Store, Via, DAILY_LIMIT};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

/// The sources, any problem, today's count, the limit, and each update's excerpt by item id. Titles and
/// excerpts go to the canvas only.
pub fn view(store: &Store, zone: &dyn Zone, now: i64) -> Result<Value, String> {
    let sources: Vec<Value> = store
        .sources()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|s| json!({ "id": s.id, "url": s.url, "name": s.name, "problem": s.problem }))
        .collect();
    let excerpts: serde_json::Map<String, Value> = store
        .update_excerpts()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(id, text)| (id.to_string(), Value::String(text)))
        .collect();
    let today = store.updates_added_today(zone, now).map_err(|e| e.to_string())?;
    Ok(json!({ "sources": sources, "today": today, "limit": DAILY_LIMIT, "excerpts": excerpts }))
}

/// Follows a feed the user typed. Returns its id.
pub fn source_add(store: &mut Store, url: &str, now: i64) -> Result<Value, String> {
    let id = store.add_source(url, now).map_err(|e| crate::store::plain_refusal(&e))?;
    Ok(json!({ "added": id }))
}

pub fn source_remove(store: &mut Store, id: i64) -> Result<Value, String> {
    store.remove_source(id).map_err(|e| e.to_string())?;
    Ok(json!({ "removed": id }))
}

/// Clears the flag when a refresh ends, however it ends.
struct Held<'a>(&'a AtomicBool);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Fetches each source not yet fetched successfully on this local day, one at a time, with no store open
/// during a fetch, then writes everything in one go. A source that fails gets a plain problem and is tried
/// again the next time the Feed opens; it does not stop the others. `lock` makes a second call return
/// `{"busy":true}` at once. Nothing calls this on a timer, at launch or on wake.
pub fn refresh(
    open: &dyn Fn() -> Result<Store, String>,
    get: &dyn Fn(&Url) -> Result<Response, FetchError>,
    zone: &dyn Zone,
    now: i64,
    lock: &AtomicBool,
) -> Result<Value, String> {
    if lock.swap(true, Ordering::SeqCst) {
        return Ok(json!({ "busy": true }));
    }
    let _held = Held(lock);
    let today = zone.date_of(now);
    let due: Vec<Source> = {
        let store = open()?;
        store
            .sources()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|s| s.fetched_at.is_none_or(|t| zone.date_of(t) != today))
            .collect()
    };
    let mut worked: Vec<(Source, Option<String>, Vec<Entry>)> = Vec::new();
    let mut failed: Vec<(i64, &'static str)> = Vec::new();
    for source in due {
        let read = fetch(&source.url, get)
            .map_err(FetchError::plain)
            .and_then(|body| parse(&body).map_err(FeedError::plain));
        match read {
            Ok(parsed) => worked.push((source, parsed.title, parsed.entries)),
            Err(why) => failed.push((source.id, why)),
        }
    }
    if worked.is_empty() && failed.is_empty() {
        return Ok(json!({ "fetched": 0, "added": 0, "failed": 0 }));
    }
    let mut store = open()?;
    for (id, why) in &failed {
        let _ = store.mark_problem(*id, why);
    }
    for (source, title, _) in &worked {
        let _ = store.mark_fetched(source.id, title.as_deref(), now);
    }
    // Read the sources again, so each carries the name its feed gave.
    let named = store.sources().map_err(|e| e.to_string())?;
    let by_source: Vec<(Source, Vec<Entry>)> = worked
        .into_iter()
        // A source the user stopped following while its fetch ran is no longer in `named`: it adds nothing.
        .filter_map(|(source, _, entries)| named.iter().find(|s| s.id == source.id).cloned().map(|s| (s, entries)))
        .collect();
    let added = store.add_updates(&by_source, zone, now).map_err(|e| e.to_string())?;
    Ok(json!({ "fetched": by_source.len(), "added": added, "failed": failed.len() }))
}

/// Opens an update's article and, only if that worked, accepts the card if it is proposed and marks it
/// done. The link comes from the store and is checked again: http or https only. The page sends an id and
/// nothing else. Returns the new state; the caller counts one `ItemActed`.
pub fn open_item(
    store: &mut Store,
    id: i64,
    opener: &dyn Fn(&str) -> bool,
    now: i64,
) -> Result<Value, String> {
    let item = store
        .list_items()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|i| i.id == id)
        .ok_or("no such item")?;
    let Action::OpenLink(link) = &item.action else { return Err("that card has no link".into()) };
    if item.kind != Kind::Update || !matches!(item.state, State::Proposed | State::Open | State::Snoozed) {
        return Err("that card cannot be opened now".into());
    }
    if !matches!(Url::parse(link).map(|u| u.scheme().to_string()).as_deref(), Ok("http" | "https")) {
        return Err("that link is not a web address".into());
    }
    if !opener(link) {
        return Err("The link could not be opened.".into());
    }
    if item.state == State::Proposed {
        store.apply(id, ItemEvent::Accept, Via::Shell, None, now).map_err(|e| e.to_string())?;
    }
    let state = store.apply(id, ItemEvent::Done, Via::Shell, None, now).map_err(|e| e.to_string())?;
    Ok(json!({ "state": state.as_str() }))
}

/// Opens `link` in the default browser. `/usr/bin/open` takes the address as one argument, never a shell.
pub fn open_in_browser(link: &str) -> bool {
    link.starts_with("http") && std::process::Command::new("/usr/bin/open").arg(link).status().is_ok_and(|s| s.success())
}
