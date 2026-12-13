//! The public feed's store side (#181, TD 2A, 2D and 3.4). Prototype build only. A feed entry becomes an
//! ordinary `update` item; its excerpt sits in `update_texts` and goes at 14 days. Article titles, links and
//! excerpts are personal data: no error here carries them.

use super::items::{upsert_in, Action, ItemDraft, Kind, Origin, Owner};
use super::{Result, Store, StoreError, Via, SECONDS_PER_DAY};
use crate::rules::Zone;
use rusqlite::{params, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use url::Url;

/// Most sources the user can follow.
pub const MAX_SOURCES: usize = 10;
/// New updates added in one local day, across all sources.
pub const DAILY_LIMIT: usize = 5;
const MAX_TITLE: usize = 200;
const MAX_EXCERPT: usize = 500;
const MAX_URL: usize = 2048;

/// A feed the user follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: i64,
    pub url: String,
    /// The feed's own title once fetched, its host until then.
    pub name: String,
    pub added_at: i64,
    pub fetched_at: Option<i64>,
    pub problem: Option<String>,
}

/// One article from a feed, already cleaned. Held in memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub excerpt: String,
    pub published: Option<i64>,
}

/// Why an address was not taken, in the plain words the page shows. These are the only store errors
/// [`plain_refusal`] lets through.
const REFUSALS: [&str; 5] = [
    "That is not a web address.",
    "A feed address must start with https://.",
    "A feed address cannot carry a user name or password.",
    "That address is too long.",
    "You can follow at most 10 sources.",
];

fn refused(why: &str) -> StoreError {
    StoreError::Db(why.into())
}

/// The sentence to show for a failed `add_source`: a refusal as written, anything else (a database fault)
/// as one generic line, so no internal word reaches the page.
pub fn plain_refusal(e: &StoreError) -> String {
    match e {
        StoreError::Db(m) if REFUSALS.contains(&m.as_str()) => m.clone(),
        _ => "The address could not be saved.".to_string(),
    }
}

/// The article's address in one form, for the repeat check only: the `url` crate's, with any `utm_`
/// parameter removed. The rest of the query is left as the feed wrote it (nothing is decoded or re-encoded),
/// and the fragment stays, so two entries that differ only by `#December_8` and `#December_7` are two
/// articles. `None` for anything that is not an http or https address.
pub fn normalise_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return None;
    }
    if let Some(query) = url.query() {
        let is_utm = |pair: &&str| pair.split('=').next().is_some_and(|k| k.to_ascii_lowercase().starts_with("utm_"));
        if query.split('&').any(|pair| is_utm(&pair)) {
            let kept: Vec<&str> = query.split('&').filter(|pair| !is_utm(pair)).collect();
            let kept = kept.join("&");
            url.set_query(if kept.is_empty() { None } else { Some(&kept) });
        }
    }
    Some(url.to_string())
}

/// `update:` and the SHA-256 of the normalised address, so a purged row does not keep a list of what was read.
fn update_key(normalised: &str) -> String {
    let digest = Sha256::digest(normalised.as_bytes());
    let mut key = String::from("update:");
    for b in digest {
        key.push_str(&format!("{b:02x}"));
    }
    key
}

fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Deletes the excerpt of every update added at or before `cutoff`, whatever its state.
pub(super) fn drop_old_texts(tx: &Transaction<'_>, cutoff: i64) -> Result<()> {
    tx.execute(
        "DELETE FROM update_texts WHERE item IN
           (SELECT id FROM items WHERE kind = 'update' AND created_at <= ?1)",
        [cutoff],
    )?;
    Ok(())
}

/// Deletes the excerpt of every purged update.
pub(super) fn drop_purged_texts(tx: &Transaction<'_>) -> Result<()> {
    tx.execute("DELETE FROM update_texts WHERE item IN (SELECT id FROM items WHERE purged_at IS NOT NULL)", [])?;
    Ok(())
}

impl Store {
    /// The feed tables, additive and safe to run twice.
    pub(super) fn migrate_feed(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS feed_sources (
               id INTEGER PRIMARY KEY AUTOINCREMENT, url TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
               added_at INTEGER NOT NULL, fetched_at INTEGER, problem TEXT);
             CREATE TABLE IF NOT EXISTS update_texts (
               item INTEGER PRIMARY KEY REFERENCES items(id), excerpt TEXT NOT NULL);",
        )?;
        // A table made before ids were never reused: rebuild it once, keeping its rows and ids, so a
        // fetch that finishes after its source was replaced cannot land on the new source.
        let sql: String =
            self.conn.query_row("SELECT sql FROM sqlite_master WHERE name = 'feed_sources'", [], |r| r.get(0))?;
        if !sql.contains("AUTOINCREMENT") {
            self.conn.execute_batch(
                "BEGIN;
                 ALTER TABLE feed_sources RENAME TO feed_sources_old;
                 CREATE TABLE feed_sources (
                   id INTEGER PRIMARY KEY AUTOINCREMENT, url TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
                   added_at INTEGER NOT NULL, fetched_at INTEGER, problem TEXT);
                 INSERT INTO feed_sources SELECT id, url, name, added_at, fetched_at, problem FROM feed_sources_old;
                 DROP TABLE feed_sources_old;
                 COMMIT;",
            )?;
        }
        Ok(())
    }

    /// Follows a feed and returns its id. https only, no user info, at most 10 sources. The same address
    /// again is the same source. Whether the address is a public one is checked where it is fetched.
    pub fn add_source(&mut self, url: &str, now: i64) -> Result<i64> {
        let mut parsed = Url::parse(url.trim()).map_err(|_| refused(REFUSALS[0]))?;
        if parsed.scheme() != "https" || parsed.host_str().is_none_or(str::is_empty) {
            return Err(refused(REFUSALS[1]));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(refused(REFUSALS[2]));
        }
        parsed.set_fragment(None);
        let canonical = parsed.to_string();
        if canonical.len() > MAX_URL {
            return Err(refused(REFUSALS[3]));
        }
        let host = parsed.host_str().unwrap_or_default().to_string();
        let tx = self.write_tx()?;
        let existing: Option<i64> =
            tx.query_row("SELECT id FROM feed_sources WHERE url = ?1", [&canonical], |r| r.get(0)).optional()?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let n: i64 = tx.query_row("SELECT count(*) FROM feed_sources", [], |r| r.get(0))?;
        if n as usize >= MAX_SOURCES {
            return Err(refused(REFUSALS[4]));
        }
        tx.execute(
            "INSERT INTO feed_sources (url, name, added_at) VALUES (?1, ?2, ?3)",
            params![canonical, host, now],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    /// Stops following a feed. Its cards stay.
    pub fn remove_source(&mut self, id: i64) -> Result<()> {
        let tx = self.write_tx()?;
        tx.execute("DELETE FROM feed_sources WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Every source, oldest first.
    pub fn sources(&self) -> Result<Vec<Source>> {
        let mut statement = self
            .conn
            .prepare("SELECT id, url, name, added_at, fetched_at, problem FROM feed_sources ORDER BY id")?;
        let rows = statement.query_map([], |r| {
            Ok(Source {
                id: r.get(0)?,
                url: r.get(1)?,
                name: r.get(2)?,
                added_at: r.get(3)?,
                fetched_at: r.get(4)?,
                problem: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// A fetch worked: record when, take the feed's own name if it had one, and clear any problem.
    pub fn mark_fetched(&mut self, id: i64, name: Option<&str>, now: i64) -> Result<()> {
        let name = name.map(|n| cut(n.trim(), MAX_TITLE)).filter(|n| !n.is_empty());
        let tx = self.write_tx()?;
        tx.execute(
            "UPDATE feed_sources SET fetched_at = ?2, problem = NULL, name = COALESCE(?3, name) WHERE id = ?1",
            params![id, now, name],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// A fetch failed: say so in plain words. `fetched_at` stays, so the source is tried again.
    pub fn mark_problem(&mut self, id: i64, problem: &str) -> Result<()> {
        let tx = self.write_tx()?;
        tx.execute("UPDATE feed_sources SET problem = ?2 WHERE id = ?1", params![id, cut(problem, 200)])?;
        tx.commit()?;
        Ok(())
    }

    /// The excerpt of each update that still has one, by item id.
    pub fn update_excerpts(&self) -> Result<HashMap<i64, String>> {
        let mut statement = self.conn.prepare("SELECT item, excerpt FROM update_texts")?;
        let rows = statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// How many updates were added on `now`'s local day.
    pub fn updates_added_today(&self, zone: &dyn Zone, now: i64) -> Result<usize> {
        let (from, to) = day_bounds(zone, now);
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM items WHERE kind = 'update' AND created_at >= ?1 AND created_at < ?2",
            params![from, to],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// Adds the new articles of each source, in one write transaction, and returns how many went in.
    ///
    /// Skipped: an entry whose title cleans to nothing (it would roll the whole batch back), one published
    /// more than 14 days before `now`, and any key already in `items` in any state, so a fetch never
    /// rewrites a card or brings back a dismissed or purged one. It stops at 5 updates on the local day.
    /// Sources are taken in turn, newest first within each; undated entries come last.
    pub fn add_updates(&mut self, by_source: &[(Source, Vec<Entry>)], zone: &dyn Zone, now: i64) -> Result<usize> {
        let (from, to) = day_bounds(zone, now);
        let oldest = now - super::items::UPDATE_DAYS * SECONDS_PER_DAY;
        let tx = self.write_tx()?;
        let today: i64 = tx.query_row(
            "SELECT count(*) FROM items WHERE kind = 'update' AND created_at >= ?1 AND created_at < ?2",
            params![from, to],
            |r| r.get(0),
        )?;
        let mut room = DAILY_LIMIT.saturating_sub(today as usize);
        let mut added = 0;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let queues: Vec<(&Source, Vec<&Entry>)> = by_source
            .iter()
            .map(|(source, entries)| {
                let mut list: Vec<&Entry> = entries.iter().collect();
                // Newest first; no date last. The sort is stable, so a feed's own order breaks ties.
                list.sort_by_key(|e| std::cmp::Reverse(e.published.unwrap_or(i64::MIN)));
                (source, list)
            })
            .collect();
        // Sources take turns across days: start after the source that got the latest card, so the first five do
        // not use every day's five and starve the rest. A source that is gone, or no card yet, starts at the first.
        let last_id: Option<i64> = tx
            .query_row(
                "SELECT s.id FROM items i JOIN feed_sources s ON s.url = i.subject
                 WHERE i.kind = 'update' ORDER BY i.id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let mut queues = queues;
        if let Some(last) = last_id {
            queues.sort_by_key(|(source, _)| (source.id <= last, source.id));
        }
        let mut round = 0;
        while room > 0 && queues.iter().any(|(_, list)| round < list.len()) {
            for (source, list) in &queues {
                let Some(entry) = list.get(round) else { continue };
                if room == 0 {
                    break;
                }
                if entry.published.is_some_and(|p| p < oldest) {
                    continue;
                }
                let title = cut(entry.title.trim(), MAX_TITLE);
                let Some(normalised) = normalise_url(&entry.url).filter(|u| u.len() <= MAX_URL) else { continue };
                if title.is_empty() {
                    continue;
                }
                let key = update_key(&normalised);
                if !seen.insert(key.clone()) {
                    continue;
                }
                let known: Option<i64> =
                    tx.query_row("SELECT id FROM items WHERE dedupe_key = ?1", [&key], |r| r.get(0)).optional()?;
                if known.is_some() {
                    continue;
                }
                let why = format!("From {}", cut(&source.name, MAX_TITLE));
                let draft = ItemDraft {
                    kind: Kind::Update,
                    title: &title,
                    why: &why,
                    rule: "feed",
                    owner: Owner::Me,
                    account: None,
                    external: None,
                    subject: Some(&source.url),
                    dedupe_key: &key,
                    due_at: None,
                    action: Action::OpenLink(entry.url.trim().to_string()),
                    classification: "personal",
                    origin: Origin::Outside,
                };
                let id = upsert_in(&tx, &draft, Via::Rule, now)?;
                tx.execute(
                    "INSERT OR REPLACE INTO update_texts (item, excerpt) VALUES (?1, ?2)",
                    params![id, cut(entry.excerpt.trim(), MAX_EXCERPT)],
                )?;
                added += 1;
                room -= 1;
            }
            round += 1;
        }
        tx.commit()?;
        Ok(added)
    }
}

/// The start and end of `now`'s local day, in epoch seconds.
fn day_bounds(zone: &dyn Zone, now: i64) -> (i64, i64) {
    let day = zone.date_of(now);
    let next = crate::rules::Date::from_days(day.days() + 1);
    (zone.at(day, 0), zone.at(next, 0))
}
