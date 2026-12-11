//! The native prompt for the user's own model key (#168, decision 0009). A modal `NSAlert` with a provider pop-up,
//! a base URL, a model name and a secure field for the key. It runs in the shell's own process on the main thread,
//! so the key is typed into native UI: no web view, no Tauri command and no event ever carries it.
//!
//! `Typed` holds what was typed, key included. It has no `Debug`, `Display` or `Serialize`, and nothing here logs.

use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSPopUpButton, NSSecureTextField, NSTextField, NSView};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};

/// What the prompt returned.
pub struct Typed {
    pub provider: &'static str,
    pub base_url: String,
    pub model: String,
    pub key: String,
}

const PROVIDERS: [(&str, &str); 2] = [("Anthropic", "anthropic"), ("OpenAI-compatible", "openai")];
const WIDTH: f64 = 360.0;
const ROW: f64 = 24.0;
const GAP: f64 = 8.0;

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn rect(y: f64) -> NSRect {
    NSRect::new(NSPoint::new(0.0, y), NSSize::new(WIDTH, ROW))
}

/// Shows the prompt. `prefill` brings back what was typed (not the key) after a refusal. `None` is Cancel.
pub fn ask(mtm: MainThreadMarker, prefill: Option<&Typed>) -> Option<Typed> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns("Model key"));
    alert.setInformativeText(&ns(
        "Your own key for a model, kept in your keychain. Chat will send what you type to this provider. Use made-up data only.",
    ));
    alert.setAlertStyle(NSAlertStyle::Informational);
    alert.addButtonWithTitle(&ns("Save"));
    alert.addButtonWithTitle(&ns("Cancel"));

    let height = ROW * 4.0 + GAP * 3.0;
    let view = NSView::initWithFrame(mtm.alloc(), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, height)));
    let step = ROW + GAP;

    let popup = NSPopUpButton::initWithFrame_pullsDown(mtm.alloc(), rect(step * 3.0), false);
    let titles: Vec<Retained<NSString>> = PROVIDERS.iter().map(|(t, _)| ns(t)).collect();
    popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
    if let Some(p) = prefill {
        if let Some(i) = PROVIDERS.iter().position(|(_, id)| *id == p.provider) {
            popup.selectItemAtIndex(i as isize);
        }
    }

    let field = |y: f64, placeholder: &str, text: &str| -> Retained<NSTextField> {
        let f = NSTextField::initWithFrame(mtm.alloc(), rect(y));
        f.setPlaceholderString(Some(&ns(placeholder)));
        f.setStringValue(&ns(text));
        f
    };
    let base = field(step * 2.0, "Base URL (OpenAI-compatible only), https", prefill.map_or("", |p| p.base_url.as_str()));
    let model = field(step, "Model name", prefill.map_or("", |p| p.model.as_str()));
    let key = NSSecureTextField::initWithFrame(mtm.alloc(), rect(0.0));
    key.setPlaceholderString(Some(&ns("Key")));

    view.addSubview(&popup);
    view.addSubview(&base);
    view.addSubview(&model);
    view.addSubview(&key);
    alert.setAccessoryView(Some(&view));
    alert.layout();

    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    let provider = PROVIDERS.get(popup.indexOfSelectedItem().max(0) as usize).map_or("anthropic", |(_, id)| *id);
    Some(Typed { provider, base_url: base.stringValue().to_string(), model: model.stringValue().to_string(), key: key.stringValue().to_string() })
}

/// A plain notice with one button.
pub fn notice(mtm: MainThreadMarker, title: &str, text: &str) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(text));
    alert.addButtonWithTitle(&ns("OK"));
    alert.runModal();
}
