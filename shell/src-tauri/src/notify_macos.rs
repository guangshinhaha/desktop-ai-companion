//! The macOS notification centre, through `UNUserNotificationCenter` (#166, decision 0010). The OS holds
//! each request and fires it with the app quit, so there is no timer and no resident process.
//!
//! The centre is touched only when the process runs from an app bundle: a bare binary crashes there
//! ([`in_bundle`]). Every wait on a completion handler is capped, and none runs on the main thread (the
//! reconcile always runs on a worker). Item text is personal data: no error here carries it, and no
//! category, action or text input is registered, so no notification button can run anything.

use crate::notify::{item_from_payload, Notifier, Pending, Planned};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread};
use objc2_foundation::{
    NSArray, NSBundle, NSCalendar, NSCalendarUnit, NSDate, NSDictionary, NSError, NSNumber, NSObject,
    NSObjectProtocol, NSString,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNCalendarNotificationTrigger, UNMutableNotificationContent,
    UNNotification, UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::ptr::NonNull;
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::Duration;

/// How long any call waits for the centre to answer.
const WAIT: Duration = Duration::from_secs(2);

/// Whether this process runs from an `.app`. `tauri-build` may embed an `Info.plist` with an identifier,
/// so the bundle id alone is not a safe test (decision 0010 point 1).
pub fn in_bundle() -> bool {
    NSBundle::mainBundle().bundlePath().to_string().ends_with(".app")
}

pub fn bundle_id() -> Option<String> {
    NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string())
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

fn failed(error: *mut NSError) -> Option<String> {
    // SAFETY: the centre passes either null or a valid error for the length of the handler.
    unsafe { error.as_ref() }.map(|e| format!("the notification centre refused it (code {})", e.code()))
}

/// What the officer's System Settings say: `on`, `off` or `not asked`.
pub fn permission() -> Result<&'static str, String> {
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: valid for the length of the handler.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let _ = tx.send(status);
    });
    center().getNotificationSettingsWithCompletionHandler(&block);
    let status = rx.recv_timeout(WAIT).map_err(|_| "the notification centre did not answer".to_string())?;
    Ok(match status {
        UNAuthorizationStatus::Authorized | UNAuthorizationStatus::Provisional | UNAuthorizationStatus::Ephemeral => "on",
        UNAuthorizationStatus::Denied => "off",
        _ => "not asked",
    })
}

/// Asks for alert and sound permission, never provisional (decision 0010 point 7). The prompt waits for the
/// officer, so this does not wait for the answer; `done` runs when it comes.
pub fn request_permission(done: impl Fn(bool) + Send + Sync + 'static) {
    let block = RcBlock::new(move |granted: objc2::runtime::Bool, _error: *mut NSError| done(granted.as_bool()));
    center().requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &block,
    );
}

/// The centre, as the app's notifier.
pub struct SystemNotifier;

impl SystemNotifier {
    fn identifiers(ids: &[String]) -> Retained<NSArray<NSString>> {
        let strings: Vec<Retained<NSString>> = ids.iter().map(|id| NSString::from_str(id)).collect();
        NSArray::from_retained_slice(&strings)
    }
}

/// The time of a calendar trigger, to the second.
fn fire_at_of(request: &UNNotificationRequest) -> Option<i64> {
    let trigger = request.trigger()?.downcast::<UNCalendarNotificationTrigger>().ok()?;
    Some(trigger.nextTriggerDate()?.timeIntervalSince1970().round() as i64)
}

impl Notifier for SystemNotifier {
    fn pending(&self) -> Result<Vec<Pending>, String> {
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |requests: NonNull<NSArray<UNNotificationRequest>>| {
            // SAFETY: valid for the length of the handler; read into plain values before it returns.
            let requests = unsafe { requests.as_ref() };
            let held: Vec<Pending> = requests
                .iter()
                .filter_map(|r| {
                    Some(Pending {
                        id: r.identifier().to_string(),
                        fire_at: fire_at_of(&r)?,
                        body: r.content().title().to_string(),
                    })
                })
                .collect();
            let _ = tx.send(held);
        });
        center().getPendingNotificationRequestsWithCompletionHandler(&block);
        rx.recv_timeout(WAIT).map_err(|_| "the notification centre did not answer".to_string())
    }

    fn delivered(&self) -> Result<Vec<String>, String> {
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |shown: NonNull<NSArray<UNNotification>>| {
            // SAFETY: as in `pending`.
            let shown = unsafe { shown.as_ref() };
            let ids: Vec<String> = shown.iter().map(|n| n.request().identifier().to_string()).collect();
            let _ = tx.send(ids);
        });
        center().getDeliveredNotificationsWithCompletionHandler(&block);
        rx.recv_timeout(WAIT).map_err(|_| "the notification centre did not answer".to_string())
    }

    fn add(&self, p: &Planned) -> Result<(), String> {
        let content = UNMutableNotificationContent::new();
        // The title is all the OS keeps: the item's title, or "1 thing due" with names hidden.
        content.setTitle(&NSString::from_str(&p.body));
        if let Some(item) = p.item {
            let key = NSString::from_str("item");
            let value = NSNumber::new_i64(item);
            let info: Retained<NSDictionary<NSString, AnyObject>> =
                NSDictionary::from_slices(&[&*key], &[&*value as &AnyObject]);
            // SAFETY: the dictionary holds only an NSString key and an NSNumber, both property-list types.
            unsafe { content.setUserInfo(&*(Retained::as_ptr(&info) as *const NSDictionary)) };
        }
        let date = NSDate::dateWithTimeIntervalSince1970(p.fire_at as f64);
        let units = NSCalendarUnit::Year
            | NSCalendarUnit::Month
            | NSCalendarUnit::Day
            | NSCalendarUnit::Hour
            | NSCalendarUnit::Minute
            | NSCalendarUnit::Second;
        let parts = NSCalendar::currentCalendar().components_fromDate(units, &date);
        let trigger = UNCalendarNotificationTrigger::triggerWithDateMatchingComponents_repeats(&parts, false);
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&p.id),
            &content,
            Some(&trigger),
        );
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.send(failed(error));
        });
        center().addNotificationRequest_withCompletionHandler(&request, Some(&block));
        match rx.recv_timeout(WAIT) {
            Ok(None) => Ok(()),
            Ok(Some(why)) => Err(why),
            Err(_) => Err("the notification centre did not answer".into()),
        }
    }

    fn remove_pending(&self, ids: &[String]) {
        center().removePendingNotificationRequestsWithIdentifiers(&Self::identifiers(ids));
    }

    fn remove_delivered(&self, ids: &[String]) {
        center().removeDeliveredNotificationsWithIdentifiers(&Self::identifiers(ids));
    }
}

// MARK: the click

/// Reads the one key a notification carries.
fn payload_of(info: &NSDictionary) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for key in info.allKeys().iter() {
        let Some(name) = key.downcast_ref::<NSString>() else { return serde_json::Value::Null };
        let Some(value) = info.objectForKey(&*key) else { return serde_json::Value::Null };
        let number = value.downcast_ref::<NSNumber>().map(|n| serde_json::Value::from(n.longLongValue()));
        map.insert(name.to_string(), number.unwrap_or(serde_json::Value::Null));
    }
    serde_json::Value::Object(map)
}

define_class!(
    /// Opens the item a clicked notification names. It registers no action: a click only navigates.
    #[unsafe(super(NSObject))]
    #[name = "CompanionNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            // Show it even while the app is frontmost: a reminder must not be swallowed.
            handler.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let info = response.notification().request().content().userInfo();
            if let Some(item) = item_from_payload(&payload_of(&info)) {
                crate::notify::clicked(item);
            }
            handler.call(());
        }
    }
);

/// The delegate is held weakly by the centre, so it is kept here for the life of the process.
struct Held(#[allow(dead_code)] Retained<Delegate>);
// SAFETY: the delegate has no state and the centre calls it from its own queue.
unsafe impl Send for Held {}
unsafe impl Sync for Held {}
static DELEGATE: OnceLock<Held> = OnceLock::new();

/// Called once, before Tauri's event loop starts (decision 0010 point 8): sets the click delegate, asks for
/// permission and makes the centre the app's notifier. Does nothing outside an app bundle.
pub fn launch(after_permission: impl Fn() + Send + Sync + 'static) {
    if !in_bundle() {
        return;
    }
    let delegate: Retained<Delegate> = {
        let allocated = Delegate::alloc();
        // SAFETY: `init` of a plain NSObject subclass.
        unsafe { msg_send![allocated, init] }
    };
    center().setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    let _ = DELEGATE.set(Held(delegate));
    crate::notify::set_notifier(Box::new(SystemNotifier));
    request_permission(move |_| after_permission());
}
