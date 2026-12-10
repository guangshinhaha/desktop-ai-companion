import Foundation

public struct ReplayReport {
    public enum Outcome: Equatable {
        case finished
        /// The step could not be done or its check never passed. The reason holds names and labels, never values.
        case diverged(step: String, reason: String)
        /// The officer did not approve the step, so its approved action never ran. Earlier steps may have:
        /// `completed` lists them.
        case notApproved(step: String)
        /// Refused before the first action (precondition, unsupported task).
        case refused(String)
        /// The officer stopped the run. Nothing was done after the stop.
        case stopped(step: String)
    }
    public var outcome: Outcome
    public var completed: [String]
    /// The steps never tried. A step an action was tried on is never here (#138).
    public var notRun: [String]
    /// True when an action was tried on the outcome's step, by the step itself or by recovery, and the step was
    /// not confirmed. It is then in neither `completed` nor `notRun`: look at the app for that one.
    public var actionTried: Bool = false
    /// True only for a divergence that means the target's interface is not what was recorded: the target was
    /// not found or matched more than one element, or the step's own check never held. False for anything else
    /// (a dialog, a failed audit write, a closed window, a failed action), so a re-verification flag is never
    /// raised for a reason that is not the interface (#42).
    public var interfaceChanged: Bool = false

    /// What the terminal says when `step` was not approved. It says nothing was done only when no step
    /// completed and no action was tried (#143).
    public func notApprovedLine(step: String) -> String {
        let before = completed.isEmpty ? "" : "; steps already done: \(completed.joined(separator: ", "))"
        // Recovery may have typed into the step before the officer rejected it.
        if actionTried { return "step \(step) was not approved after an attempt; check the app" + before }
        if completed.isEmpty { return "step \(step) was not approved, and nothing was done" }
        return "step \(step) was not approved and was not done" + before
    }
}

/// One line of the live progress view (PRD C-3). Names and the task's own `say` text only, never run values.
public struct ReplayProgress: Equatable {
    public enum Kind: String { case started, done, paused, resumed }
    public var kind: Kind
    public var step: String
    public var say: String
    /// 1-based position of the step, and the number of steps.
    public var index: Int
    public var total: Int
}

/// Replays a task step by step (PRD E-1, E-4; TD 5.2, 5.3, 7.1).
/// For each step: find the element, ask the officer first if the step may commit, act through an
/// accessibility action, then wait for the step's checks. It never guesses between two matching elements.
/// Without a `recovery` source any surprise stops the run. With one (#34), a divergence asks for help within
/// strict bounds (see `recover`); recovery never approves, never acts on anything consequential, and never
/// runs for a step that needs approval once its action was taken.
public final class Replayer {
    public static let defaultCeiling: TimeInterval = 30

    let task: ReplayTask
    let inputs: RunInputs
    let host: ReplayHost
    let gate: ApprovalGate
    let ceiling: TimeInterval
    let log: (String) -> Void
    let audit: AuditSink?
    let control: RunControl?
    let progress: ((ReplayProgress) -> Void)?
    let recovery: RecoverySource?
    let recoveryPolicy: RecoveryPolicy

    public init(task: ReplayTask, inputs: RunInputs, host: ReplayHost, gate: ApprovalGate,
                ceiling: TimeInterval = Replayer.defaultCeiling, audit: AuditSink? = nil,
                control: RunControl? = nil, recovery: RecoverySource? = nil, recoveryPolicy: RecoveryPolicy = RecoveryPolicy(),
                progress: ((ReplayProgress) -> Void)? = nil, log: @escaping (String) -> Void) {
        self.task = task; self.inputs = inputs; self.host = host; self.gate = gate
        self.ceiling = ceiling; self.audit = audit; self.control = control; self.progress = progress; self.log = log
        self.recovery = recovery; self.recoveryPolicy = recoveryPolicy
    }

    /// The step whose approval is in the trail but whose action has not been taken. A stop in that gap says so.
    private var approvedNotActed: String?
    /// Whether an action was tried on the step now running, by the step itself or by recovery.
    private var tried = false
    /// The tree the current step's target was found in. `UINode.parent` is weak and the real host builds a new
    /// tree on every snapshot, so without this the found node's `recordedPath` would read nil once `findTarget`
    /// returns, and the post-approval comparison would fail on every real run.
    private var foundRoot: UINode?
    private var cancelled: (() -> Bool)? { control.map { c in { c.isStopped } } }
    private var stopAsked: Bool { control?.isStopped ?? false }

    /// Runs the task and records it (TD 7.2): `run_started` first, then per step what the officer decided,
    /// then `step_diverged` if it stopped and `run_finished` always. When a record cannot be written the run
    /// stops, so nothing is done that the trail does not know about.
    public func run() -> ReplayReport {
        tried = false
        if let audit, !audit.record(AuditEvent(.runStarted)) {
            return ReplayReport(outcome: .refused("the audit trail could not be written; nothing was done"),
                                completed: [], notRun: task.steps.map(\.id))
        }
        let report = runSteps()
        if let audit {
            var outcome = "finished"
            func list(_ ids: [String]) -> String { ids.isEmpty ? "none" : ids.joined(separator: ", ") }
            let unactedApproval = approvedNotActed.map { " The approval for step \($0) was recorded and its action was not taken." } ?? ""
            func unconfirmed(_ step: String) -> String {
                report.actionTried ? " An action was attempted at step \(step) and is not confirmed: check the app." : ""
            }
            switch report.outcome {
            case .diverged(let step, let reason):
                // Reasons name steps and elements, never run values (see the report type).
                _ = audit.record(AuditEvent(.stepDiverged, step: step, shown: ApprovalGate.safe(reason)))
                // A stop that was asked stays on the trail when the run ends by diverging.
                if stopAsked {
                    var shown = "Stopped by the officer. The run had already diverged at step \(step). Completed: \(list(report.completed)). Not run: \(list(report.notRun))."
                    shown += unactedApproval + unconfirmed(step)
                    _ = audit.record(AuditEvent(.runStopped, step: step, shown: ApprovalGate.safe(shown)))
                }
                outcome = "diverged"
            case .stopped(let step):
                // Step ids and counts only. This is the record of the stop (PRD C-4).
                var shown = "Stopped by the officer at step \(step). Completed: \(list(report.completed)). Not run: \(list(report.notRun))."
                shown += unactedApproval + unconfirmed(step)
                _ = audit.record(AuditEvent(.runStopped, step: step, shown: ApprovalGate.safe(shown)))
                outcome = "stopped"
            case .notApproved: outcome = "not_approved"
            case .refused: outcome = "refused"
            case .finished: break
            }
            _ = audit.record(AuditEvent(.runFinished, shown: outcome))
        }
        return report
    }

    private func runSteps() -> ReplayReport {
        var done: [String] = []
        func report(_ o: ReplayReport.Outcome, at index: Int, interfaceChanged: Bool = false) -> ReplayReport {
            ReplayReport(outcome: o, completed: done, notRun: task.steps[(tried ? index + 1 : index)...].map(\.id),
                         actionTried: tried, interfaceChanged: interfaceChanged)
        }

        func stopReport(at index: Int) -> ReplayReport {
            report(.stopped(step: task.steps[index].id), at: index)
        }

        for pre in task.preconditions {
            if let why = awaitCheck(pre, step: nil, ceiling: ceiling) {
                if stopAsked { return stopReport(at: 0) }
                return report(.refused("precondition not met: \(why)"), at: 0)
            }
        }
        log("precondition(s) met: \(task.preconditions.count)")

        for (i, step) in task.steps.enumerated() {
            tried = false
            let here = { (k: ReplayProgress.Kind) in
                ReplayProgress(kind: k, step: step.id, say: ApprovalGate.safe(step.say), index: i + 1, total: self.task.steps.count)
            }
            // Pause holds the run here, between steps. A stop is checked after, and again before every action.
            control?.holdWhilePaused(onPause: { progress?(here(.paused)) }, onResume: { progress?(here(.resumed)) })
            if stopAsked { return stopReport(at: i) }
            progress?(here(.started))
            log("step \(ApprovalGate.safe(step.id)): \(ApprovalGate.safe(step.say))")
            // The run's ceiling caps a step's own timeout; a task cannot lengthen the run.
            let stepCeiling = min(step.timeoutSeconds ?? ceiling, ceiling)

            // One recovery budget per step, shared by finding and checking (TD 5.4: three attempts, then the officer).
            var spent = 0
            let hold: () -> Void = { self.control?.holdWhilePaused(onPause: { self.progress?(here(.paused)) }, onResume: { self.progress?(here(.resumed)) }) }

            // 1. Find the element. Two matches is a divergence, never a guess. None, or a dialog in the way,
            // may be recovered: nothing has been done for this step yet.
            var match: Match
            switch findTarget(step, ceiling: stepCeiling) {
            case .success(let m): match = m
            case .failure(let d):
                if d.stopped { return stopReport(at: i) }
                guard recovery != nil, !d.reason.hasPrefix(Self.ambiguousPrefix) else {
                    return report(.diverged(step: step.id, reason: d.reason), at: i, interfaceChanged: d.interface)
                }
                switch recover(step, divergence: d.reason, spent: &spent, hold: hold, resume: { self.findTarget(step, ceiling: stepCeiling) }) {
                case .recovered(let m): match = m
                case .stopped: return stopReport(at: i)
                case .gaveUp(let why): return report(.diverged(step: step.id, reason: why), at: i, interfaceChanged: d.interface)
                }
            }
            log("  found: \(ApprovalGate.safe(match.locator.summary))")

            // 2. The gate. Nothing below runs for a step that needs approval unless the officer said y.
            var approval: Approval?
            let gated = Self.mustAsk(step, live: match.node)
            if gated {
                let shown = ApprovalGate.makeCard(step: step, task: task, inputs: inputs, target: match.node).shown
                switch gate.request(step: step, task: task, inputs: inputs, target: match.node) {
                case .rejected:
                    // A stop while the card is open answers it no; the stop is what is recorded.
                    // A rejection records no values: only `approved` carries the card (decision 0005).
                    if stopAsked { return stopReport(at: i) }
                    _ = audit?.record(AuditEvent(.rejected, step: step.id))
                    return report(.notApproved(step: step.id), at: i)
                case .approved(let a):
                    // A pause pressed while the card was open holds here, before the approval is recorded,
                    // so nothing the officer approved is acted on while the run is paused.
                    control?.holdWhilePaused(onPause: { progress?(here(.paused)) }, onResume: { progress?(here(.resumed)) })
                    if stopAsked { return stopReport(at: i) }
                    // The record comes before the action. No record, no action.
                    if let audit, !audit.record(AuditEvent(.approved, step: step.id, shown: shown)) {
                        return report(.diverged(step: step.id, reason: "the audit trail could not be written, so the approved action was not taken"), at: i)
                    }
                    approvedNotActed = step.id
                    approval = a
                }
                // The officer may have taken a while. Look again, once, and act only on what is there now.
                guard let snap = host.snapshot() else {
                    return report(.diverged(step: step.id, reason: "the window is gone after approval; the approved action was not taken"), at: i)
                }
                if let d = unexpectedDialog(in: snap, step: step) {
                    return report(.diverged(step: step.id, reason: "\(d) appeared after approval; the approved action was not taken"), at: i)
                }
                switch Resolver.resolve(step.target, in: snap) {
                // Same role and label is not enough: a look-alike with another DOM id, or the same control at
                // another position, is a different element. Two nil paths are equal only when neither node
                // has a window or web area above it (see `recordedPath`).
                case .found(let m) where m.node.role == match.node.role && m.node.label == match.node.label
                                         && m.node.domId == match.node.domId
                                         && m.node.recordedPath == match.node.recordedPath
                                         && Self.mustAsk(step, live: m.node):
                    match = m
                    foundRoot = snap
                default:
                    return report(.diverged(step: step.id, reason: "the element changed or went away after approval; the approved action was not taken"), at: i)
                }
            }

            // 3. Act. Last look at the stop: after this, nothing is done for a step the officer stopped.
            if stopAsked { return stopReport(at: i) }
            approvedNotActed = nil
            tried = true
            let acted = perform(step, on: match.node, approval: approval)
            // 4. Wait for the checks.
            switch acted {
            case .failed(let why):
                // A failed action stops the run even if a check already passes: that check never proved the action happened.
                let tail = gated ? " The step may or may not have taken effect: check the app before running again." : ""
                return report(.diverged(step: step.id, reason: "the action failed (\(why)).\(tail)"), at: i)
            case .ok:
                if let (why, interface) = awaitChecks(step, ceiling: stepCeiling, gated: gated) {
                    if stopAsked { return stopReport(at: i) }
                    // A gated step's action may have taken effect: it is never recovered or retried. The officer looks.
                    guard recovery != nil, !gated else {
                        return report(.diverged(step: step.id, reason: why), at: i, interfaceChanged: interface)
                    }
                    // Recovery waits for the checks again; it never does the step's action a second time.
                    let recheck: () -> Swift.Result<Void, Divergence> = {
                        guard let (w, iface) = self.awaitChecks(step, ceiling: stepCeiling, gated: false) else { return .success(()) }
                        return .failure(Divergence(reason: w, stopped: self.stopAsked, interface: iface))
                    }
                    switch recover(step, divergence: why, spent: &spent, hold: hold, resume: recheck) {
                    case .recovered: break
                    case .stopped: return stopReport(at: i)
                    case .gaveUp(let w): return report(.diverged(step: step.id, reason: w), at: i, interfaceChanged: interface)
                    }
                }
            }
            done.append(step.id)
            progress?(here(.done))
            log("  done: \(ApprovalGate.safe(step.id))")
        }
        return ReplayReport(outcome: .finished, completed: done, notRun: [])
    }

    // MARK: recovery

    enum RecoveryEnd<T> { case recovered(T), stopped, gaveUp(String) }

    /// Up to three attempts on one step (TD 5.4), then the officer. `spent` is the step's budget, shared by every
    /// stage of the step. Each attempt: look at the window, build the
    /// request (the one builder), ask, hold for any pause, look at the window again, check the answer against it,
    /// record it, and only then act. A recovery act is written to the trail as `recovered` before it is done; a
    /// refused answer as `step_diverged`. A stop is honoured
    /// before asking, after the answer, and before acting; a pause, however late it is read, holds before each request, after each answer, before acting and after recovering.
    /// Holds while paused, however late the pause arrived, then says whether a stop was asked for. A pause read
    /// by a stop check is held here too, not passed over.
    private func settled(_ hold: () -> Void) -> Bool {
        guard let control else { return false }
        while true {
            hold()
            control.checkpoint()
            switch control.state {
            case .stopped: return true
            case .paused: continue
            case .running: return false
            }
        }
    }

    func recover<T>(_ step: ReplayTask.Step, divergence first: String, spent: inout Int, hold: () -> Void,
                    resume: () -> Swift.Result<T, Divergence>) -> RecoveryEnd<T> {
        guard let recovery else { return .gaveUp(first) }
        let officer = "The officer is asked to look."
        var last = first
        let max = RecoveryPolicy.maxAttempts
        while spent < max {
            spent += 1
            let attempt = spent
            if settled(hold) { return .stopped }
            guard let root = host.snapshot() else { return .gaveUp("\(last). Recovery could not see the window. \(officer)") }
            let built: RecoveryRequest.Built
            switch RecoveryRequest.build(step: step, task: task, inputs: inputs, root: root, divergence: ApprovalGate.safe(last),
                                         attempt: attempt, policy: recoveryPolicy, readValue: { self.host.value(of: $0) }) {
            case .failure(let r): return .gaveUp("\(first). Recovery was not asked: \(r.reason). \(officer)")
            case .success(let b): built = b
            }
            log("  recovery: asking (attempt \(attempt) of \(max))")
            let reply = recovery.ask(built.json)
            // As after an approval card: nothing recovery answered is acted on while the run is paused.
            if settled(hold) { return .stopped }
            guard let reply else { return .gaveUp("\(last). Recovery gave no answer. \(officer)") }
            let head = "Recovery at step \(step.id) (attempt \(attempt) of \(max))"
            func refused(_ why: String) -> String? {
                // The refusal is a record too. No record, no further attempt.
                if let audit, !audit.record(AuditEvent(.stepDiverged, step: step.id, shown: ApprovalGate.safe("\(head): the answer was refused: \(why). It was not acted on."))) {
                    return "\(first). The audit trail could not be written, so recovery stopped there. \(officer)"
                }
                return nil
            }
            func written(_ shown: String) -> Bool {
                guard let audit else { return true }
                return audit.record(AuditEvent(.recovered, step: step.id, shown: ApprovalGate.safe(shown)))
            }
            switch RecoveryAnswer.parse(reply, step: step, task: task) {
            case .failure(let rej):
                if let stop = refused(rej.reason) { return .gaveUp(stop) }
                if rej.malformed { return .gaveUp("\(last). Recovery's answer was not usable (\(rej.reason)). \(officer)") }
                last = "recovery's answer was refused: \(rej.reason)"
                continue
            case .success(.askOfficer(let why)):
                return .gaveUp("\(last). Recovery asked for the officer: \(why)")
            case .success(.retry):
                guard written("\(head): wait for the step again. Why: \(last).") else {
                    return .gaveUp("\(first). The audit trail could not be written, so recovery stopped there. \(officer)")
                }
            case .success(.setValue(let ref)):
                // The pause comes first: the window is read and the answer checked after the last point the run
                // can be held, so what is checked is what is typed into. The record still comes before the act.
                if settled(hold) { return .stopped }
                guard let now = host.snapshot() else { return .gaveUp("\(last). Recovery could not see the window. \(officer)") }
                let node: UINode
                switch RecoveryAnswer.check(ref: ref, built: built, step: step, task: task, now: now) {
                case .failure(let rej):
                    if let stop = refused(rej.reason) { return .gaveUp(stop) }
                    last = "recovery's answer was refused: \(rej.reason)"
                    continue
                case .success(let n): node = n
                }
                guard written("\(head): type the step's own input into \(node.role) \"\(node.label ?? "")\". Why: \(last).") else {
                    return .gaveUp("\(first). The audit trail could not be written, so recovery stopped there. \(officer)")
                }
                guard let input = step.value, let v = inputs.resolve(input) else { return .gaveUp("\(first). No value for this step. \(officer)") }
                // Last look at the stop, after the record and before the act, as the main path has before `perform`.
                // A pause read only here is not held: the window was checked a moment ago, and a stop is what must not be missed.
                if stopAsked { return .stopped }
                tried = true
                let result = host.setValue(node, to: v.reveal())
                if case .failed(let why) = result { return .gaveUp("\(first). Recovery's action failed (\(why)). \(officer)") }
            }
            switch resume() {
            case .success(let t):
                if settled(hold) { return .stopped }
                log("  recovered")
                return .recovered(t)
            case .failure(let d):
                if d.stopped || stopAsked { return .stopped }
                if d.reason.hasPrefix(Self.ambiguousPrefix) { return .gaveUp(d.reason) }
                last = d.reason
            }
        }
        return .gaveUp("\(last). Recovery was tried \(max) times on this step. \(officer)")
    }

    // MARK: finding

    struct Divergence: Error { let reason: String; var stopped = false; var interface = false }
    static let ambiguousPrefix = "ambiguous: "

    func findTarget(_ step: ReplayTask.Step, ceiling: TimeInterval) -> Swift.Result<Match, Divergence> {
        var sawWindow = false // no window at all is not an interface change: the officer closed it, or the app quit
        let r: Waiting.Result<Match> = Waiting.until(ceiling: ceiling, wait: host.wait, now: host.now, cancelled: cancelled) {
            guard let root = host.snapshot() else { sawWindow = false; return .keepWaiting }
            sawWindow = true
            if let d = unexpectedDialog(in: root, step: step) { return .stop("\(d) is open before the step; it was not clicked") }
            switch Resolver.resolve(step.target, in: root) {
            case .found(let m): foundRoot = root; return .done(m)
            case .ambiguous(let a): return .stop("\(Self.ambiguousPrefix)\(a.candidates.count) elements match the target equally (\(a.locator.summary))")
            case .notFound: return .keepWaiting
            }
        }
        switch r {
        case .done(let m): return .success(m)
        case .ceiling: return .failure(Divergence(reason: "element not found within \(Int(ceiling)) s", interface: sawWindow))
        case .stopped(let why): return .failure(Divergence(reason: why, interface: why.hasPrefix(Self.ambiguousPrefix)))
        case .cancelled: return .failure(Divergence(reason: "stopped by the officer", stopped: true))
        }
    }

    // MARK: acting

    /// The task's own rule (`needsApproval`, which also holds the rule for the chosen option), plus what is
    /// actually on screen: a commit-looking label, or a set_value or select that landed on something that is
    /// not a field. The descriptor may carry no label at all.
    static func mustAsk(_ step: ReplayTask.Step, live node: UINode) -> Bool {
        if step.needsApproval { return true }
        if node.label.map(ReplayTask.looksLikeCommit) ?? false { return true }
        switch step.action {
        case .press: return true
        case .setValue: return !ReplayTask.textRoles.contains(node.role)
        case .select: return !ReplayTask.choiceRoles.contains(node.role)
        }
    }

    /// The only place that acts. A step that needs approval must arrive with the approval for that very step.
    func perform(_ step: ReplayTask.Step, on node: UINode, approval: Approval?) -> ActionResult {
        if Self.mustAsk(step, live: node), approval?.stepId != step.id {
            return .failed("no approval for this step")
        }
        switch step.action {
        case .press:
            return host.press(node)
        case .setValue, .select:
            guard let ref = step.value, let v = inputs.resolve(ref) else { return .failed("no value for this step") }
            if step.action == .setValue { return host.setValue(node, to: v.reveal()) }
            // Opening a pop-up and pressing the option it already shows leaves Chrome's select with nothing
            // chosen (issue #70: the first option, which is selected from page load). Nothing to do then;
            // the step's value_equals check still reads the field and decides.
            if host.value(of: node) == v.reveal() { return .ok }
            return host.choose(node, option: v.reveal())
        }
    }

    // MARK: checks

    /// Waits until every check of the step passes. Returns nil on success, or why not.
    func awaitChecks(_ step: ReplayTask.Step, ceiling: TimeInterval, gated: Bool) -> (String, Bool)? {
        var last = "no window"
        var sawWindow = false // a window that is gone is not an interface change
        let r: Waiting.Result<Void> = Waiting.until(ceiling: ceiling, wait: host.wait, now: host.now, cancelled: cancelled) {
            guard let root = host.snapshot() else { sawWindow = false; return .keepWaiting }
            sawWindow = true
            guard let failing = checksFailure(step, root: root) else { return .done(()) }
            // A passing check wins over a dialog that the step expects; otherwise a new dialog is a stop.
            if let d = unexpectedDialog(in: root, step: step) { return .stop("unexpected dialog: \(d) appeared and was not clicked. The step's action is not confirmed and the dialog is still open") }
            last = failing
            return .keepWaiting
        }
        switch r {
        case .done: return nil
        case .ceiling:
            let tail = gated ? " The step may or may not have taken effect: check the app before running again." : ""
            return ("check not met within \(Int(ceiling)) s: \(last)." + tail, sawWindow)
        case .stopped(let why): return (why, false)
        case .cancelled: return ("stopped by the officer", false)
        }
    }

    func awaitCheck(_ c: ReplayTask.Check, step: ReplayTask.Step?, ceiling: TimeInterval) -> String? {
        var last = "no window"
        let r: Waiting.Result<Void> = Waiting.until(ceiling: ceiling, wait: host.wait, now: host.now, cancelled: cancelled) {
            guard let root = host.snapshot() else { return .keepWaiting }
            if let f = failure(of: c, step: step, root: root) { last = f; return .keepWaiting }
            return .done(())
        }
        if case .done = r { return nil }
        return last
    }

    /// nil when every check passes, else a description of the first one that does not.
    func checksFailure(_ step: ReplayTask.Step, root: UINode?) -> String? {
        guard let root else { return "no window" }
        for c in step.expect { if let f = failure(of: c, step: step, root: root) { return f } }
        return nil
    }

    func failure(of c: ReplayTask.Check, step: ReplayTask.Step?, root: UINode) -> String? {
        switch c.kind {
        case .exists, .appears:
            guard let t = c.target else { return "\(c.kind.rawValue) has no target" }
            if case .found = Resolver.resolve(t, in: root) { return nil }
            return "\(c.kind.rawValue) \(describe(t)) is not true yet"
        case .disappears:
            guard let t = c.target else { return "disappears has no target" }
            if case .notFound = Resolver.resolve(t, in: root) { return nil }
            return "disappears \(describe(t)) is not true yet"
        case .windowTitle:
            guard let m = c.matches else { return "window_title has no pattern" }
            if let title = root.label, Resolver.glob(m, title) { return nil }
            return "window title does not match \"\(m)\""
        case .valueEquals:
            guard let t = c.target ?? step?.target, let ref = c.value, let want = inputs.resolve(ref) else {
                return "value_equals has nothing to compare"
            }
            guard case .found(let m) = Resolver.resolve(t, in: root) else { return "value_equals: the field is not found" }
            guard let have = host.value(of: m.node) else { return "value_equals: the field value cannot be read" }
            // Neither side is printed: only the fact that they differ.
            return have == want.reveal() ? nil : "value_equals: the field does not hold the run's input"
        }
    }

    func describe(_ d: Descriptor) -> String {
        "role=\(d.role ?? "-") label=\(d.label.map { "\"\($0)\"" } ?? d.labelMatches.map { "~\"\($0)\"" } ?? "-")"
    }

    // MARK: dialogs

    static let dialogRoles: Set<String> = ["AXDialog", "AXSheet", "AXPopover"]

    /// A dialog on screen that the step did not expect. Described by role only, never by its text.
    func unexpectedDialog(in root: UINode, step: ReplayTask.Step) -> String? {
        let expected = step.expect.contains { c in
            c.target.map { $0.role.map(Self.dialogRoles.contains) ?? false } ?? false
        }
        if expected { return nil }
        for n in [root] + root.descendants where Self.isDialog(n) {
            // Never quote the dialog's text: it can hold a value from this run (a name, an email).
            return "a dialog"
        }
        return nil
    }

    static func isDialog(_ n: UINode) -> Bool {
        dialogRoles.contains(n.role) || (n.subrole.map { $0 == "AXDialog" || $0 == "AXApplicationDialog" || $0 == "AXSystemDialog" } ?? false)
    }
}
