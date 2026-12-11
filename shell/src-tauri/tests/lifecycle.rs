//! A source scan that ties the main window's wiring in `lib.rs` to the pure functions tested in `window.rs`
//! and `card.rs` (#253, decision 0018). Window code cannot run headless, so this checks the wiring is there.

const LIB: &str = include_str!("../src/lib.rs");

/// The text of `fn name`, from its signature to the next top-level item.
fn body(name: &str) -> &'static str {
    let sig = format!("fn {name}(");
    let start = LIB.find(&sig).unwrap_or_else(|| panic!("fn {name} not found"));
    let rest = &LIB[start..];
    let end = rest.find("\n}\n").map_or(rest.len(), |i| i + 3);
    &rest[..end]
}

fn line_of(needle: &str) -> usize {
    LIB.lines().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle} not found"))
}

#[test]
fn show_main_builds_from_the_spec_and_hides_on_close() {
    let b = body("show_main");
    for want in ["MAIN_SPEC", "main_page(", "close_action(", "prevent_close", "hide()"] {
        assert!(b.contains(want), "show_main lacks {want}");
    }
    assert!(!b.contains("Focused(false)"), "the main window must stay open on blur");
}

#[test]
fn the_dock_icon_follows_window_activation() {
    assert!(LIB.contains("window::activation(window::current())"));
}

#[test]
fn a_dock_click_shows_the_main_window() {
    let l = LIB.lines().position(|l| l.contains("RunEvent::Reopen")).expect("Reopen arm");
    assert!(LIB.lines().nth(l).unwrap().contains("show_main"));
}

#[test]
fn the_openers_go_through_the_cfg_switched_routers() {
    let shortcut = LIB.split("fn run()").nth(1).expect("run");
    assert!(shortcut.contains("open_from_shortcut_or_tray(app)"), "shortcut");
    assert!(shortcut.contains("open_from_shortcut_or_tray(tray.app_handle())"), "tray click");
    assert!(shortcut.contains("set_click_handler(move |item| open_on_item(&handle, item))"), "notification click");
    assert!(body("open_on_item").contains("show_main(app, Some(item))"));
    assert!(body("open_on_item").contains("open_canvas_at(app, Some(item))"));
    assert!(body("open_from_shortcut_or_tray").contains("show_main(app, None)"));
    assert!(body("open_from_shortcut_or_tray").contains("toggle_canvas(app)"));
}

#[test]
fn the_click_handler_is_registered_before_the_launch_window_is_built() {
    assert!(line_of("notify::set_click_handler(") < line_of("show_main(app.handle(), None)"));
}

#[test]
fn the_default_macos_menu_stays_on() {
    // It carries Quit, Close Window and the Edit items (copy and paste).
    assert!(!LIB.contains("enable_macos_default_menu"));
}

#[test]
fn the_card_commands_touch_only_the_card_slot() {
    for name in ["card_get", "card_set"] {
        let b = body(name);
        assert!(b.contains("session.card"), "{name}");
        for banned in ["open_store", "store::", "std::fs", "chat::", "usage::"] {
            assert!(!b.contains(banned), "{name} mentions {banned}");
        }
    }
}

#[test]
fn the_card_commands_exist_only_in_the_prototype_build() {
    for name in ["fn card_get(", "fn card_set("] {
        let at = LIB.find(name).expect(name);
        let before = &LIB[..at];
        let attrs: Vec<&str> = before.lines().rev().take(3).collect();
        assert!(attrs.iter().any(|l| l.contains("cfg(feature = \"prototype\")")), "{name} must be cfg-gated");
    }
    assert!(LIB.contains("#[cfg(feature = \"prototype\")]\n            card_get"));
    assert!(LIB.contains("#[cfg(feature = \"prototype\")]\n            card_set"));
}

#[test]
fn the_briefing_command_exists_only_in_the_prototype_build() {
    let at = LIB.find("async fn briefing_take(").expect("briefing_take");
    let attrs: Vec<&str> = LIB[..at].lines().rev().take(3).collect();
    assert!(attrs.iter().any(|l| l.contains("cfg(feature = \"prototype\")")), "briefing_take must be cfg-gated");
    assert!(LIB.contains("#[cfg(feature = \"prototype\")]\n            briefing_take"));
}

#[test]
fn the_officer_canvas_functions_are_not_reshaped() {
    // Their bodies still act only on the canvas label.
    for name in ["open_canvas_at", "toggle_canvas", "close_canvas", "expand_canvas"] {
        let b = body(name);
        assert!(!b.contains("window::MAIN") && !b.contains("show_main"), "{name}");
    }
}
