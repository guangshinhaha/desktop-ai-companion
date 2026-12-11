//! The two native things a sign-in needs from macOS: a prompt for the OAuth client the user typed in, and the
//! system browser. Not compiled into a `no-keychain` build. The prompt's answers come back on the child's
//! standard output only, never through arguments, environment variables or files (decision 0017 section 5.2),
//! and the scripts below hold no user data.

use super::Client;
use std::process::{Command, Stdio};

/// One `display dialog`. None if the user cancelled or the prompt could not run.
fn ask(script: &str) -> Option<String> {
    let out = Command::new("/usr/bin/osascript").arg("-e").arg(script).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The OAuth client id and secret, typed into a native prompt. Tauri's own dialogs take no text.
pub fn ask_client() -> Option<Client> {
    let id = ask(
        "text returned of (display dialog \"Google OAuth client ID (from your Google app, #180)\" default answer \"\" with title \"Companion: connect an account\" buttons {\"Cancel\", \"Next\"} default button \"Next\")",
    )?;
    let secret = ask(
        "text returned of (display dialog \"Google OAuth client secret\" default answer \"\" with hidden answer with title \"Companion: connect an account\" buttons {\"Cancel\", \"Connect\"} default button \"Connect\")",
    )?;
    Some(Client { id, secret })
}

/// Opens a sign-in page in the system browser. The URL is one argument; no shell is involved. Only https.
pub fn open_in_browser(url: &str) -> bool {
    url.starts_with("https://") && Command::new("/usr/bin/open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}
