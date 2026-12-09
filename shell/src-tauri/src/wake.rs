//! The wake event (#164, TD 2B): rules run when the Mac wakes, with no timer. The observer needs no OS
//! permission; it listens for the workspace's wake notification.

/// Calls `f` each time the Mac wakes up, on the thread the notification is posted from. `f` must
/// be quick: the caller hands any real work to a thread of its own.
#[cfg(target_os = "macos")]
pub fn on_wake(f: impl Fn() + Send + Sync + 'static) {
    use block2::RcBlock;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
    use objc2_foundation::NSNotification;
    use std::ptr::NonNull;

    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let block = RcBlock::new(move |_note: NonNull<NSNotification>| f());
    // SAFETY: the name is the system's own constant, and the block is `'static`, `Send` and `Sync`. The
    // center keeps the observer for the life of the app, so the returned token is not kept.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceDidWakeNotification), None, None, &block)
    };
    drop(observer);
}

#[cfg(not(target_os = "macos"))]
pub fn on_wake(_f: impl Fn() + Send + Sync + 'static) {}
