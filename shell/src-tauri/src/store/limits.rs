//! The daily cap on background model calls (#175, TD 2E and 2F "Limits"). One row per Singapore day holds
//! how many calls the background work has made; nothing else. A call is counted when it is allowed, before
//! it is made, so a call that fails or is thrown away still counts: the cap is on spend, not on success.
//! The stop switch is the pause flag of #173 (`set_paused`): one switch, one copy of the rule, and
//! [`Store::spend_sync_call`] looks at it first.

use super::connections::PAUSED;
use super::{Result, Store};
use rusqlite::OptionalExtension;

/// Background model calls a day, until Shin chooses another number. Each is one call to the one adapter.
/// Nothing in the app raises it at run time, so the web view cannot either.
pub const DAILY_SYNC_CAP: u32 = 40;

const SECONDS_PER_DAY: i64 = 86_400;
/// Singapore is UTC+8 all year (decision on usage days, #110).
const SGT_OFFSET: i64 = 8 * 3600;
/// Days kept in the ledger. Only today's row is ever read; the rest is trimmed.
const KEEP_DAYS: i64 = 7;

/// The Singapore day number of unix second `t`.
fn day(t: i64) -> i64 {
    (t + SGT_OFFSET).div_euclid(SECONDS_PER_DAY)
}

/// The unix second at which Singapore day `d` begins.
fn day_start(d: i64) -> i64 {
    d * SECONDS_PER_DAY - SGT_OFFSET
}

/// What the gate said about one background model call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spend {
    /// Go ahead; `used` is today's count including this call.
    Allowed { used: u32 },
    /// The stop switch is on. Nothing was counted.
    Stopped,
    /// Today's calls are used. Extraction waits until `resumes_at`, the next Singapore midnight.
    Capped { resumes_at: i64 },
}

impl Store {
    /// The `sync_model_calls` table. Additive and idempotent. The CHECK keeps a raw write from going negative.
    pub(super) fn migrate_limits(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_model_calls (
               day INTEGER PRIMARY KEY,
               used INTEGER NOT NULL CHECK (used >= 0));",
        )?;
        Ok(())
    }

    /// Asks to make one background model call at `now` under a cap of `cap` a day. The stop switch is read
    /// and the count raised in one write transaction, so two handles cannot both take the last call, and a
    /// switch thrown before this begins always wins. Every error is an error, never an `Allowed`.
    pub fn spend_sync_call(&mut self, now: i64, cap: u32) -> Result<Spend> {
        let today = day(now);
        let tx = self.write_tx()?;
        let stopped: Option<String> =
            tx.query_row("SELECT value FROM settings WHERE key = ?1", [PAUSED], |r| r.get(0)).optional()?;
        if stopped.as_deref() == Some("1") {
            return Ok(Spend::Stopped);
        }
        let used: i64 = tx
            .query_row("SELECT used FROM sync_model_calls WHERE day = ?1", [today], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        if used >= i64::from(cap) {
            return Ok(Spend::Capped { resumes_at: day_start(today + 1) });
        }
        tx.execute(
            "INSERT INTO sync_model_calls (day, used) VALUES (?1, 1) ON CONFLICT(day) DO UPDATE SET used = used + 1",
            [today],
        )?;
        tx.execute("DELETE FROM sync_model_calls WHERE day < ?1", [today - KEEP_DAYS])?;
        tx.commit()?;
        Ok(Spend::Allowed { used: used as u32 + 1 })
    }

    /// The only JSON the web view gets about the limits: whether background work is stopped, the cap, today's
    /// count and, once the cap is spent, when extraction starts again (`resumes_at`, unix seconds, else null).
    pub fn background_view_json(&self, now: i64, cap: u32) -> Result<serde_json::Value> {
        let today = day(now);
        let used: i64 = self
            .conn
            .query_row("SELECT used FROM sync_model_calls WHERE day = ?1", [today], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        let waiting = used >= i64::from(cap);
        Ok(serde_json::json!({
            "stopped": self.paused()?,
            "cap": cap,
            "used": used,
            "waiting": waiting,
            "resumes_at": if waiting { Some(day_start(today + 1)) } else { None },
        }))
    }
}
