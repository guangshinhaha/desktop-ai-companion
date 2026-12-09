//! The wake observer (#164): posting the system's wake notification calls the handler.
#![cfg(target_os = "macos")]

use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[test]
fn a_wake_notification_calls_the_handler() {
    let woke = Arc::new(AtomicBool::new(false));
    let flag = woke.clone();
    companion_shell::wake::on_wake(move || flag.store(true, Ordering::SeqCst));
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    unsafe { center.postNotificationName_object(NSWorkspaceDidWakeNotification, None) };
    assert!(woke.load(Ordering::SeqCst), "the handler ran");
}
