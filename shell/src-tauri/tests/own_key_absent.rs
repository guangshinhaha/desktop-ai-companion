//! The default build holds no key prompt, no key read and no route (#168, decision 0009). The test reads the bytes of
//! the shell binary this crate just built and looks for three things only the own-key code carries: the prompt's
//! title, the keychain item's service name and the date of Anthropic's version header. With `own-key` all three must
//! be there (the control that shows the probe can see); without it, none.
//!
//! Run it for both: `cargo test --test own_key_absent` and `cargo test --features own-key --test own_key_absent`.
//! Compiled-in strings are not removed from a release build, so this is a real check of what ships. (`strip` removes
//! symbols, not string data.)

use std::fs;

const PROBES: [(&str, &str); 3] = [
    ("the prompt's title", "Your own key for a model, kept in your keychain"),
    ("the keychain service name", "sg.gov.grl.companion.prototype.model-key"),
    ("Anthropic's version header date", "2023-06-01"),
];

fn contains(hay: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    hay.windows(n.len()).any(|w| w == n)
}

#[test]
fn the_binary_holds_the_own_key_code_only_when_the_feature_is_on() {
    let bin = fs::read(env!("CARGO_BIN_EXE_companion-shell")).unwrap();
    let want = cfg!(feature = "own-key");
    for (what, probe) in PROBES {
        assert_eq!(contains(&bin, probe), want, "{what}: want present = {want}");
    }
}
