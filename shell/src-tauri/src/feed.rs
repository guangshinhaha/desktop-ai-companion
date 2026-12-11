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
/// too), control, invisible and direction-changing characters removed, spaces collapsed, then cut to `max`
/// characters.
pub fn clean(raw: &str, max: usize) -> String {
    let stripped = strip_tags(raw);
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
    ok.then(|| raw.to_string())
}

/// RSS dates are RFC 2822, Atom dates RFC 3339. Anything else is no date.
fn date_of(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    OffsetDateTime::parse(raw, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(raw, &Rfc2822))
        .ok()
        .map(OffsetDateTime::unix_timestamp)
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
