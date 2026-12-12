//! Which shell each build runs (#253, decision 0018). The officer build is the menu-bar popup; the prototype
//! has a main window with a Dock icon.

use companion_shell::store::Profile;
use companion_shell::window::*;

#[test]
fn each_profile_runs_its_own_shell() {
    assert_eq!(shell(Profile::Officer), Shell::MenuBarPopup);
    assert_eq!(shell(Profile::Prototype), Shell::MainWindow);
}

#[test]
fn the_dock_icon_follows_the_shell() {
    assert_eq!(activation(Shell::MenuBarPopup), Activation::Accessory);
    assert_eq!(activation(Shell::MainWindow), Activation::Regular);
}

#[test]
fn the_main_window_is_a_normal_window() {
    assert!(MAIN_SPEC.decorations);
    assert!(MAIN_SPEC.resizable);
    assert!(!MAIN_SPEC.always_on_top);
    assert!(!MAIN_SPEC.skip_taskbar);
    assert_eq!((MAIN_SPEC.width, MAIN_SPEC.height), (900.0, 640.0));
}

#[test]
fn the_main_window_cannot_be_dragged_below_the_panel_breakpoint() {
    // main.css hides the panel at 760 px and below; crossing it makes the thread jump (#287).
    assert!(MAIN_SPEC.min_width > 760.0);
    assert!(MAIN_SPEC.min_width <= MAIN_SPEC.width);
    assert!(MAIN_SPEC.min_height <= MAIN_SPEC.height);
}

#[test]
fn only_the_main_window_hides_on_close() {
    assert_eq!(close_action(MAIN), CloseAction::Hide);
    assert_eq!(close_action("canvas"), CloseAction::Close);
    assert_eq!(close_action("approval-1"), CloseAction::Close);
}

#[test]
fn the_page_url_carries_the_item() {
    assert_eq!(main_page(None), "main.html");
    assert_eq!(main_page(Some(7)), "main.html#item=7");
}

#[test]
fn this_build_runs_the_shell_its_feature_says() {
    #[cfg(feature = "prototype")]
    assert_eq!(current(), Shell::MainWindow);
    #[cfg(not(feature = "prototype"))]
    assert_eq!(current(), Shell::MenuBarPopup);
}
