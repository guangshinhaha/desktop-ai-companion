import AppKit
import ApplicationServices
import Foundation

/// `executor-macos record`: tap and indicator on, wait for stop, both off, then write the file.
/// Nothing is written to disk until stop, and what is written holds descriptors and input names only,
/// so a crash mid-recording leaves no file at all and never a file with keystrokes in it.
/// If whoever started it goes away (`watchStarter`), it stops and writes nothing. The shell writes to the
/// pipe it holds: a `.` as a beat every couple of seconds from its main thread, and a `Q` when it quits.
/// A `Q`, or end of input, ends the recording and keeps nothing. Beats that stop for `lifelineTimeout`
/// do the same, which catches a shell that is stopped, hung, or crashed with the pipe held open by a
/// process that inherited it.
@MainActor
public final class Recorder {
    public struct Options {
        public var out: String
        public var appBundle: String
        public var name: String
        public var author: String
        public init(out: String, appBundle: String = "com.google.Chrome", name: String = "Recorded task", author: String = "officer") {
            self.out = out; self.appBundle = appBundle; self.name = name; self.author = author
        }
    }

    public enum Failure: Error, CustomStringConvertible {
        case notTrusted, notRunning(String), outExists(String), outDirMissing(String), noSteps, starterGone
        public var description: String {
            switch self {
            case .notTrusted: return "Accessibility permission is not granted to this terminal (System Settings > Privacy & Security > Accessibility)"
            case .notRunning(let b): return "no running app with bundle id \(b) to record"
            case .outExists(let p): return "\(p) already exists; choose another --out"
            case .outDirMissing(let p): return "the folder for \(p) does not exist"
            case .noSteps: return "no steps were recorded, so no file was written"
            case .starterGone: return "the app that started the recording is gone, so no file was written"
            }
        }
    }

    let options: Options
    let tap: EventTap
    let indicator = RecordingIndicator()
    let session: CaptureSession
    private var signalSources: [DispatchSourceSignal] = []
    private var starterSource: DispatchSourceRead?
    private var starterFD: Int32?
    private var lifelineTimer: DispatchSourceTimer?
    /// How long the shell may go without a beat, once its first byte has arrived. The shell beats every
    /// 2 s, and a false trip throws away an officer's recording, so this is generous: a managed laptop
    /// can delay a background app's timers, and an accessibility read can keep this process busy.
    var lifelineTimeout: TimeInterval = 30
    private var stopped = false
    private(set) var discarded = false
    /// The accessibility attributes this run turned on, to turn off again on stop.
    var woken: [(AXUIElement, String)] = []
    // Seams, so a test can reach what the real tap, the real attributes and the real disk would do.
    var startTap: () throws -> Void = {}
    var setAX: (AXUIElement, String, CFBoolean) -> Void = { el, attr, value in
        _ = AXUIElementSetAttributeValue(el, attr as CFString, value)
    }
    var writeOut: (Data, String) throws -> Void = Recorder.writePrivate

    public init(_ options: Options) {
        self.options = options
        let session = CaptureSession(source: AXSystemSource(), appBundle: options.appBundle,
                                     builder: TaskBuilder(appBundle: options.appBundle, name: options.name, author: options.author))
        self.session = session
        let tap = EventTap { type, event in session.handle(type, event) }
        self.tap = tap
        self.startTap = { try tap.start() }
    }

    /// Checks everything that can fail before the tap or the indicator is turned on.
    func preflight() throws {
        guard AXIsProcessTrusted() else { throw Failure.notTrusted }
        let url = URL(fileURLWithPath: options.out)
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.deletingLastPathComponent().path, isDirectory: &isDir), isDir.boolValue else {
            throw Failure.outDirMissing(options.out)
        }
        guard !FileManager.default.fileExists(atPath: options.out) else { throw Failure.outExists(options.out) }
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: options.appBundle).first else {
            throw Failure.notRunning(options.appBundle)
        }
        // Browsers build the page's accessibility tree only when asked (same two writes as AXApp.wake).
        // Turned back off on stop when this run turned them on, so an idle browser is left as found.
        let el = AXUIElementCreateApplication(app.processIdentifier)
        // A stuck browser must not hold the two writes, or the two that undo them, for the system's
        // default six seconds each: quit gives the recorder 6 s in all.
        AXUIElementSetMessagingTimeout(el, 2)
        for attr in ["AXEnhancedUserInterface", "AXManualAccessibility"] {
            var v: CFTypeRef?
            let wasOn = AXUIElementCopyAttributeValue(el, attr as CFString, &v) == .success && (v as? Bool) == true
            if !wasOn {
                setAX(el, attr, kCFBooleanTrue)
                woken.append((el, attr))
            }
        }
    }

    /// Blocks until stop. Returns the file's step count.
    public func run() throws -> Int {
        try preflight()
        NSApplication.shared.setActivationPolicy(.accessory)
        // The window before and after each press, to propose its check. Read on demand, never watched.
        do {
            session.snapshotter = try AXApp(bundleId: options.appBundle, observe: false)
        } catch {
            restoreWoken()
            throw error
        }
        try arm()
        NSApplication.shared.run()
        // Both are already off here (stop() ran). Write the file.
        return try finish()
    }

    /// Everything `run()` does once the recorder is ready to go: capture, the indicator, the stop signals
    /// and the watch on whoever started it. A tap that will not start puts the attributes back first.
    func arm(stdin: Int32 = STDIN_FILENO, signals: [Int32] = [SIGINT, SIGTERM, SIGHUP]) throws {
        session.start()
        do {
            try startTap()
        } catch {
            restoreWoken()
            throw error
        }
        indicator.show { [weak self] in self?.stop() }
        for sig in signals {
            signal(sig, SIG_IGN)
            let s = DispatchSource.makeSignalSource(signal: sig, queue: .main)
            s.setEventHandler { [weak self] in MainActor.assumeIsolated { self?.stop() } }
            s.resume()
            signalSources.append(s)
        }
        watchStarter(stdin)
        log("recording \(options.appBundle): the menu bar shows REC. Ctrl-C or Stop in the menu ends it.")
    }

    /// Turns back off the attributes this run turned on, so an idle browser is left as found.
    func restoreWoken() {
        for (el, attr) in woken { setAX(el, attr, kCFBooleanFalse) }
        woken = []
    }

    /// The shell holds the other end of a pipe (or a socket) on `fd` and writes to it. End of input means the
    /// shell quit or died, SIGKILL included; a `Q` means it is quitting. Any other byte is a beat: the first
    /// one starts a clock that each later beat restarts, and when `lifelineTimeout` passes with none the shell
    /// is taken as stopped or hung. With no byte ever sent there is no clock: run by hand with a pipe nobody
    /// types into, or a terminal or /dev/null as input, the recorder stops on its menu item or a signal as
    /// before. Typing into such a pipe is a beat, and a typed `Q` is a quit.
    func watchStarter(_ fd: Int32) {
        var info = stat()
        guard fstat(fd, &info) == 0, [S_IFIFO, S_IFSOCK].contains(info.st_mode & S_IFMT) else { return }
        let s = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        s.setEventHandler { [weak self] in
            // Not a bare read: the silence timer reads this descriptor too, and may have taken what
            // woke this handler, which would leave a blocking read here waiting for the next beat.
            MainActor.assumeIsolated {
                guard let self else { return }
                switch self.drainStarter(fd) {
                case .gone: self.stop(discard: true)
                case .beat: self.heard()
                case .quiet: break
                }
            }
        }
        s.resume()
        starterSource = s
        starterFD = fd
    }

    /// A beat arrived: start the clock, or push its deadline out.
    private func heard() {
        let deadline = DispatchTime.now() + lifelineTimeout
        if let t = lifelineTimer {
            t.schedule(deadline: deadline, repeating: .never)
            return
        }
        let t = DispatchSource.makeTimerSource(queue: .main)
        t.setEventHandler { [weak self] in MainActor.assumeIsolated { self?.silent() } }
        t.schedule(deadline: deadline, repeating: .never)
        t.resume()
        lifelineTimer = t
    }

    /// The clock ran out. Beats may be waiting unread, because this process was busy (a long accessibility
    /// read keeps the main queue from reading them): those count. Only end of input, a `Q` or nothing at
    /// all ends the recording.
    private func silent() {
        guard let fd = starterFD else { return }
        if drainStarter(fd) == .beat { heard() } else { stop(discard: true) }
    }

    private enum Starter { case gone, beat, quiet }

    /// Reads whatever the starter has sent, without blocking.
    private func drainStarter(_ fd: Int32) -> Starter {
        var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        var buf = [UInt8](repeating: 0, count: 64)
        var beat = false
        while poll(&p, 1, 0) > 0 {
            let n = read(fd, &buf, buf.count)
            if n == 0 { return .gone }
            if n < 0 {
                if errno == EINTR { continue }
                if errno == EAGAIN { break }
                return .gone
            }
            if buf[0..<n].contains(UInt8(ascii: "Q")) { return .gone }
            beat = true
        }
        return beat ? .beat : .quiet
    }

    /// Whether the starter has gone, or said it is quitting, now. A stop ends the watch above before the
    /// file is written, and the starter can go in between. Beats waiting to be read are read and dropped.
    private func starterIsGone() -> Bool {
        guard let fd = starterFD else { return false }
        return drainStarter(fd) == .gone
    }

    /// Writes what was recorded, unless this run is to keep nothing.
    func finish() throws -> Int {
        guard !discarded, !starterIsGone() else { throw Failure.starterGone }
        guard session.builder.stepCount > 0 else { throw Failure.noSteps }
        let data = try session.builder.json()
        try writeOut(data, options.out)
        if starterIsGone() {   // gone while writing
            unlink(options.out)
            throw Failure.starterGone
        }
        if session.uncapturedSubmitKeys > 0 {
            log("note: Return pressed in a field \(session.uncapturedSubmitKeys) time(s) is not recorded; click the button instead.")
        }
        for t in session.timings {
            log(String(format: "expect %@: %@ (snapshot %.1f ms, compare %.2f ms)", t.step, t.kind, t.snapshotMs, t.compareMs))
        }
        log("stopped: tap off, indicator off. \(session.builder.stepCount) step(s), \(session.builder.preconditionCount) precondition(s) written to \(options.out)")
        return session.builder.stepCount
    }

    func stop(discard: Bool = false) {
        guard !stopped else { return }
        stopped = true
        discarded = discard
        tap.stop()
        indicator.hide()
        if !discard { session.settle() }   // the last press's effect is on screen by now
        restoreWoken()
        signalSources.forEach { $0.cancel() }
        signalSources = []
        starterSource?.cancel()
        starterSource = nil
        lifelineTimer?.cancel()
        lifelineTimer = nil
        NSApplication.shared.stop(nil)
        // stop(_:) takes effect after the next event; post one so run() returns now.
        if let e = NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0,
                                      windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0) {
            NSApplication.shared.postEvent(e, atStart: true)
        }
    }

    /// Owner-only, and never over an existing file.
    nonisolated static func writePrivate(_ data: Data, to path: String) throws {
        let fd = open(path, O_WRONLY | O_CREAT | O_EXCL, 0o600)
        guard fd >= 0 else {
            throw CocoaError(.fileWriteUnknown, userInfo: [NSLocalizedDescriptionKey: "cannot create \(path): \(String(cString: strerror(errno)))"])
        }
        defer { close(fd) }
        var off = 0
        try data.withUnsafeBytes { (buf: UnsafeRawBufferPointer) in
            while off < buf.count {
                let n = write(fd, buf.baseAddress! + off, buf.count - off)
                if n < 0 { throw CocoaError(.fileWriteUnknown, userInfo: [NSLocalizedDescriptionKey: "write failed: \(String(cString: strerror(errno)))"]) }
                off += n
            }
        }
    }

    /// A closed stderr (terminal gone) must not abort the process.
    func log(_ s: String) { fputs(s + "\n", stderr) }
}
