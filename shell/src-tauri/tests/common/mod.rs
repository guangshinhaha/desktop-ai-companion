//! The one temp-folder helper for the shell's tests. Unit tests include it too (`src/lib.rs`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Once;

/// A new folder for one test, different on every call. Call it before the test touches SQLite: it also
/// finishes SQLite's start-up (#100).
pub fn tmp(name: &str) -> PathBuf {
    // SQLite reports itself started before SQLCipher's own start-up has run, so a second thread opening
    // the process's first database can fail at `PRAGMA key` ("requires a key"). Open one here first.
    static SQLCIPHER: Once = Once::new();
    SQLCIPHER.call_once(|| drop(rusqlite::Connection::open_in_memory().unwrap()));
    // The clock alone repeats between parallel tests: macOS ticks it in microseconds. The counter keeps
    // this process's folders apart, the pid and clock keep them apart from earlier runs'.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let k = NEXT.fetch_add(1, Ordering::Relaxed);
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-{name}-{}-{n}-{k}", std::process::id()));
    std::fs::create_dir(&d).unwrap();
    d
}
