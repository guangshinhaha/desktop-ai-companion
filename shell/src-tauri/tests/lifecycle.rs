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
    assert!(body("open_from_shortcut_or_tray").contains("toggle_quick(app)"));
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

// ---- the quick-capture panel (#255) --------------------------------------------------------------------------------

/// Every line that begins an attribute before `fn name(`, going back until a line that is not one.
fn attrs_of(name: &str) -> String {
    let at = LIB.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("fn {name} not found"));
    let mut out = Vec::new();
    for l in LIB[..at].lines().rev() {
        let t = l.trim();
        if t.starts_with("#[") || t.starts_with("///") || t.starts_with("//") {
            out.push(t.to_string());
        } else {
            break;
        }
    }
    out.join("\n")
}

const PANEL_COMMANDS: [&str; 9] =
    ["quick_get", "quick_set", "quick_close", "quick_open_item", "quick_to_chat", "chat_line_take", "approval_waiting", "approval_show", "toggle_quick"];

#[test]
fn the_panel_exists_only_in_the_prototype_build() {
    for name in PANEL_COMMANDS {
        assert!(attrs_of(name).contains("cfg(feature = \"prototype\")"), "{name} must be cfg-gated");
    }
    for name in &PANEL_COMMANDS[..8] {
        assert!(LIB.contains(&format!("#[cfg(feature = \"prototype\")]\n            {name}")), "{name} must be registered under the feature");
    }
    // The officer branch still opens its canvas, and the canvas functions know nothing of the panel.
    assert!(body("open_from_shortcut_or_tray").contains("#[cfg(not(feature = \"prototype\"))]\n    toggle_canvas(app);"));
    for name in ["open_canvas_at", "toggle_canvas", "close_canvas", "expand_canvas"] {
        let b = body(name);
        assert!(!b.contains("QUICK") && !b.to_lowercase().contains("quick"), "{name} mentions the panel");
    }
}

#[test]
fn the_panel_closes_on_blur() {
    let b = body("toggle_quick");
    // The close must sit inside the blur arm itself: the toggle branch above has its own `.close()`.
    assert!(b.contains("on_window_event"), "toggle_quick must listen for window events");
    let arm = &b[b.find("Focused(false)").expect("toggle_quick lacks a Focused(false) arm")..];
    let arm = &arm[..arm.find("}\n").map_or(arm.len(), |i| i + 1)];
    // A commented-out close must not count.
    let arm: String = arm.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    assert!(arm.contains(".close()"), "the Focused(false) arm must close the panel, got: {arm}");
    for want in ["QUICK_SPEC", "quick.html", ".transparent(true)", ".shadow(true)", "Popover", "set_focus"] {
        assert!(b.contains(want), "toggle_quick lacks {want}");
    }
}

#[test]
fn the_draft_commands_touch_only_the_draft() {
    for name in ["quick_get", "quick_set"] {
        let b = body(name);
        assert!(b.contains("session.quick") && b.contains("only_quick"), "{name}");
        for banned in ["open_store", "store::", "std::fs", "chat::", "usage::", "emit"] {
            assert!(!b.contains(banned), "{name} mentions {banned}");
        }
    }
}

#[test]
fn only_the_panel_may_use_its_commands() {
    for name in ["quick_get", "quick_set", "quick_close", "quick_open_item", "quick_to_chat", "approval_waiting", "approval_show"] {
        assert!(body(name).contains("only_quick(&window)?"), "{name} must refuse any other window");
    }
    assert!(body("chat_line_take").contains("window::MAIN"));
}

#[test]
fn todo_add_announces_after_the_rules_and_clears_only_on_an_add() {
    let b = body("todo_add");
    let run_now = b.find("rules::run_now()").expect("run_now");
    let tell = b.find("quick::tell_main(&app)").expect("tell_main");
    assert!(run_now < tell, "the notice goes out after the rules have run");
    assert!(b.contains("quick::should_tell_main(window.label(), &added)"));
    assert!(b.contains("clear_if(d)") && b.contains("v.get(\"added\").is_some()"), "the draft is cleared by Rust, only on an add");
    assert!(b.contains("#[cfg(feature = \"prototype\")]"), "the notice and the clear are prototype only");
}

#[test]
fn only_answer_approval_sends_an_answer() {
    assert_eq!(LIB.matches("answer.send(").count(), 1, "one place sends an answer");
    assert!(body("answer_approval").contains("answer.send("));
    assert!(body("approval_answer").contains("Some(window.label())"), "an answer counts only from the window holding the card");
    for name in ["approval_waiting", "approval_show"] {
        let b = body(name);
        for banned in ["answer_approval", ".take()", ".send(", "approval_answer"] {
            assert!(!b.contains(banned), "{name} mentions {banned}");
        }
    }
}

#[test]
fn a_line_for_chat_moves_in_one_step_and_is_never_sent() {
    let b = body("quick_to_chat");
    for want in ["chat_line.push", "quick.set(None)", "show_main(", "\"chat-line\""] {
        assert!(b.contains(want), "quick_to_chat lacks {want}");
    }
    for banned in ["chat::", "chat_send", "usage::"] {
        assert!(!b.contains(banned), "quick_to_chat mentions {banned}");
    }
}
