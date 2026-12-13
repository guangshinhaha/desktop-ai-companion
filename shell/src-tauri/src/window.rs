//! Which shell each build runs (#253, decision 0018). The officer build is the menu-bar popup, destroyed on
//! blur. The prototype build has a main window with a Dock icon. Pure data, so both builds can test it.

use crate::store::{self, Profile};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    MenuBarPopup,
    MainWindow,
}

pub const fn shell(p: Profile) -> Shell {
    match p {
        Profile::Officer => Shell::MenuBarPopup,
        Profile::Prototype => Shell::MainWindow,
    }
}

/// The shell this binary was built as.
pub fn current() -> Shell {
    shell(store::PROFILE)
}

/// The main window's label.
pub const MAIN: &str = "main";

pub struct MainSpec {
    pub width: f64,
    pub height: f64,
    /// Smallest size a drag can reach. The width stays above the 760 px breakpoint in `main.css`, where the
    /// panel hides and the thread jumps wider in one frame (#287).
    pub min_width: f64,
    pub min_height: f64,
    pub decorations: bool,
    pub resizable: bool,
    pub always_on_top: bool,
    pub skip_taskbar: bool,
}

pub const MAIN_SPEC: MainSpec = MainSpec {
    width: 900.0,
    height: 640.0,
    min_width: 780.0,
    min_height: 480.0,
    decorations: true,
    resizable: true,
    always_on_top: false,
    skip_taskbar: false,
};

/// The prototype's quick-capture panel's label (#255). Its page is `quick.html`.
pub const QUICK: &str = "quick";

/// The panel: one centred glass panel. No frame, no resizing, so nothing moves it.
pub const QUICK_SPEC: MainSpec = MainSpec {
    width: 560.0,
    height: 440.0,
    min_width: 560.0,
    min_height: 440.0,
    decorations: false,
    resizable: false,
    always_on_top: true,
    skip_taskbar: true,
};

/// The page the main window loads. A notification click adds the item in the hash, which `today.js` reads.
pub fn main_page(item: Option<i64>) -> String {
    match item {
        Some(id) => format!("main.html#item={id}"),
        None => "main.html".to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    Close,
    Hide,
}

/// The red button and Cmd+W hide the main window; every other window closes as before.
pub fn close_action(label: &str) -> CloseAction {
    if label == MAIN {
        CloseAction::Hide
    } else {
        CloseAction::Close
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Accessory,
    Regular,
}

pub const fn activation(s: Shell) -> Activation {
    match s {
        Shell::MenuBarPopup => Activation::Accessory,
        Shell::MainWindow => Activation::Regular,
    }
}
