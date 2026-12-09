# 0010: macOS holds and fires reminders, through a native call from the shell

Status: picked from the spike, 3 Dec 2026. The live check on the author's Mac is open, as are the cases marked **not measured**. Refs #165, #166, TD Sections 2C, 10 and 15.

## Decision

The shell schedules reminders with `UNUserNotificationCenter`, called from its Rust core through `objc2-user-notifications`. No helper process and no Tauri notification plugin. The one-shot timer is not used, so no performance exception is needed.

| Option | Why or why not |
|---|---|
| **Native call from the Rust core (chosen)** | A pending request fired with the scheduling process gone. No timer, no resident process. `objc2-user-notifications` and `block2` are already in `shell/src-tauri/Cargo.lock`, so they become direct dependencies |
| `tauri-plugin-notification` | Cannot schedule on macOS (below) |
| A Swift helper in the bundle | A second binary to sign under the app's identifier, for a call Rust can make. Not tested |
| One-shot timer in the app | Fires only while the app runs, and breaks "no timers while idle" |

## What the spike ran

A throwaway Rust binary using the crate versions above, hand-assembled into `.app` bundles, on one Mac: macOS 14.3, Apple silicon, no signing identity. Made-up text only. Permission was **provisional** (`UNAuthorizationOptionProvisional`): macOS grants it without a prompt and delivers quietly to Notification Center, with no banner or sound. No spike code is merged.

## Bundle and signing

| Case | Result |
|---|---|
| Bare binary (how the shell runs today) | Crashes in `currentNotificationCenter`: `bundleProxyForCurrentProcess is nil` |
| `.app` with only the linker's ad hoc signature, as `tauri build` leaves it with no signing identity | Refused (`UNErrorDomain 1`). The signature's identifier is `<binary name>-<hash>`, not the bundle identifier |
| `.app` signed ad hoc (`codesign --force -s -`), run from under `/private/tmp` | Refused. `usernoted`: "Failed to validate ... for use with identifier" |
| The same bundle copied to `~/Applications` | Provisional permission granted; scheduling works, started by `open` or by running the binary inside the bundle |

- **Tauri:** a copy of the shell built with tauri-cli 2.13.0 and `bundle.active: true` fails `codesign --verify` and carries the identifier `companion_shell-<hash>`. Adding `bundle.macOS.signingIdentity: "-"` gives an ad hoc signature with the bundle identifier, and verify passes. That copy of the shell was inspected, not launched.
- **Developer ID:** not needed for provisional permission on this Mac. `spctl` rejects the ad hoc bundle, so it is not distributable. **Not measured:** full (banner) permission and its prompt on an ad hoc app, a Developer ID build, and a managed laptop.

## Tauri's plugin

`tauri-plugin-notification` 2.4.0 does not schedule on macOS. Read from its source, not run: `src/desktop.rs` `show()` never reads `schedule` and sends at once through `notify-rust`, and `request_permission` and `permission_state` always answer "granted".

## Behaviour

| Question | Result |
|---|---|
| App quit | **Fired.** An interval and a calendar trigger were added, the process exited, and each was delivered at its time with no spike process running |
| Waking the Mac | `pmset -g sched` listed the same wake events with two requests pending as before. **Not measured:** an actual sleep across a fire time |
| Missed time: asleep, lid closed or powered off | **Not measured.** Apple's pages that were read do not say |
| Missed time: scheduled when already past | A calendar trigger 60 s or a day in the past: `add` reports success and it is **delivered at once** |
| Restart with requests pending | **Not measured.** Apple's pages that were read do not say |
| Pending limit | Up to 99 requests were all kept. Adding 100, 101, 150 or 300 left 98 to 100 pending. `add` reported success for every one, and the dropped ones were neither the soonest nor the latest. Removing some did not bring dropped ones back. Of 150 added and due within a minute, 98 were pending and 98 were delivered |
| Cancel and replace | Adding with the same identifier replaced the request. `removePendingNotificationRequestsWithIdentifiers` removed it |
| A new build of the app, ad hoc signed | The new build **cannot see** what an earlier build scheduled or delivered: its lists are empty and `removeAllPendingNotificationRequests` leaves the old requests alone. They can **still fire**: two did with a newer build installed. With the old bytes back, they were listed again, one of them 100 minutes later. Not every old request lasted: a few could not be found again, and the cause was not isolated. Permission stayed. Identical bytes copied back changed nothing |
| A new build, signed with the requirement `designated => identifier "<bundle id>"` | Between two such builds, the second listed the first's pending request and removed it. By default an ad hoc signature's designated requirement is its code hash |
| Permission missing | `add` fails with `UNErrorDomain 1` |
| Click with the app quit | **Not measured** (needs a person). Apple: the delegate must be set on the centre before the app finishes launching |

Apple documents a limit of 64 pending notifications for iOS only, keeping the soonest. macOS 14.3 did not behave that way.

## What #166 has to do

1. **Bundle and sign.** `bundle.active: true`, `signingIdentity: "-"`, and run from a normal folder such as `~/Applications`. Do not touch the notification centre when the process has no bundle (tests, `cargo run`), or it crashes.
2. **Separate identifiers.** The prototype and officer builds need different bundle identifiers. Today they share one, and would likely share, replace and clear each other's pending requests (not tested).
3. **Never exceed the limit.** Schedule only the soonest 64 at most, and refill on each recompute. Past the limit the system drops requests silently, including, possibly, a time the user set.
4. **Never add a past time.** It would show immediately, and again on every recompute. The store decides what to do about a missed one.
5. **Reconcile on every launch.** Read the pending requests and make them match the store. This covers whatever restart turns out to do, and adds what a new build cannot see.
6. **Keep one signing identity across builds** (below). Without it, an update leaves old reminders that the app cannot cancel: a done item can still notify (PRD N-5), and rescheduling it may show it twice (not measured).
7. **Ask for full permission** (alert and sound), not provisional, and say in the app when it is refused or off.
8. **Set the click delegate before Tauri's event loop starts**, and check it with the app quit.
9. **Keep notification text small.** The operating system stores it outside the encrypted store: the title, or "1 thing due" with names hidden (TD 2C), and an opaque item identifier. Nothing else.

## Signing across builds: open

| Option | Why or why not |
|---|---|
| **A stable signing certificate (recommended)**, self-signed or from Apple | The designated requirement then names the certificate, not the code hash, so builds should share requests. **Not tested.** Making or installing a certificate is the author's step |
| Ad hoc with an identifier-only designated requirement | Shared requests between two builds, with no certificate. But any program that signs itself with the same identifier meets the requirement, and keychain access is tied to it. The effect on the store key and the model key (0009) is not tested, so this needs its own review before use |
| Plain ad hoc | Acceptable only while the data is made up, knowing that old reminders survive an update |

## Live check

Run on the author's Mac. It needs the Command Line Tools only. A copy that asked for provisional permission compiled with Swift 5.10 and scheduled; the prompt path has not been run.

```sh
mkdir -p ~/Applications/Live165.app/Contents/MacOS && cd ~/Applications
cat > /tmp/live165.swift <<'EOF'
import Foundation
import UserNotifications
let c = UNUserNotificationCenter.current(), done = DispatchSemaphore(value: 0)
let secs = Double(CommandLine.arguments.dropFirst().first ?? "60")!
c.requestAuthorization(options: [.alert, .sound]) { ok, e in
  print("permission:", ok, e?.localizedDescription ?? "")
  let n = UNMutableNotificationContent()
  n.title = "Made-up reminder"
  let at = Calendar.current.dateComponents([.year, .month, .day, .hour, .minute, .second], from: Date() + secs)
  c.add(UNNotificationRequest(identifier: "live165", content: n,
        trigger: UNCalendarNotificationTrigger(dateMatching: at, repeats: false))) { e in
    print("scheduled in \(Int(secs)) s:", e?.localizedDescription ?? "ok"); done.signal()
  }
}
done.wait()
EOF
swiftc /tmp/live165.swift -o Live165.app/Contents/MacOS/Live165
cat > Live165.app/Contents/Info.plist <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>sg.gov.tech.grl.companion.live165</string>
<key>CFBundleName</key><string>Live165</string>
<key>CFBundleExecutable</key><string>Live165</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
EOF
codesign --force -s - Live165.app
Live165.app/Contents/MacOS/Live165 90
```

Allow the prompt. If the first run fails because the prompt was still open, run the last line again.

| Check | Do | Record |
|---|---|---|
| Fires with the app quit (the Done when) | The command exits by itself. Wait 90 s | Did a banner appear? What did the prompt and the System Settings entry look like? |
| Sleep | Run with `120`, close the lid for 5 minutes | Did the Mac stay asleep? Did it arrive on opening, or not at all? |
| Restart | Run with `600`, restart at once | Did it arrive at its time? If the Mac was still off at that time, did it arrive later? |
| Click | Click a delivered banner | Did Live165 start? If it did, a second reminder arrives about 60 s later |

Afterwards delete `~/Applications/Live165.app` and its entry under System Settings, Notifications.
