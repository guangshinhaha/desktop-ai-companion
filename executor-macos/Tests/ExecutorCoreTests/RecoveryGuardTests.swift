import XCTest
@testable import ExecutorCore

/// Issue #118. `RecoveryAnswer.check` refuses a set_value in several ways, and a press answer is now refused
/// as malformed before `check` runs, so these tests send `set_value` answers that parse and only `check` can
/// refuse. Each one fails if its guard is removed. Synthetic data only.
final class RecoveryGuardTests: XCTestCase {
    typealias Picking = RecoveryReplayTests.PickingModel
    nonisolated(unsafe) static let retype: [String: Any] = ["answer": "act", "action": "set_value", "value": ["input": "full_name"]]
    static let pauseLine = #"{"jsonrpc":"2.0","method":"replay.pause"}"#
    static let resumeLine = #"{"jsonrpc":"2.0","method":"replay.resume"}"#

    /// The form with a notice dialog in front, so the find stage diverges ("a dialog is open before the step") and recovery
    /// is asked. The dialog goes when the model is asked, so the field is at the same place, in the live tree, when
    /// `check` looks.
    func dialogHost(fieldLabel: String) -> FakeHost {
        let h = FakeHost()
        func form(_ dialog: Bool) -> UINode {
            let f = provisioningForm()
            let kids = f.children[0].children.map { $0.domId == "full-name" ? UINode(role: $0.role, label: fieldLabel, domId: $0.domId) : $0 }
            let web = UINode(role: "AXWebArea", label: "New staff account", children: kids)
            var top = [web]
            if dialog {
                top.append(UINode(role: "AXGroup", children: [UINode(role: "AXStaticText", label: "Scheduled maintenance tonight"),
                                                              UINode(role: "AXButton", label: "Close", domId: "notice-close")],
                                  subrole: "AXApplicationDialog"))
            }
            return UINode(role: f.role, label: f.label, children: top)
        }
        h.tree = form(true)
        pendingClear = { h.tree = form(false) }
        return h
    }
    var pendingClear: (() -> Void)?

    /// Runs the task with recovery answering `plan`. The dialog is cleared when the model is asked.
    func run(_ h: FakeHost, task: ReplayTask, _ plan: [(String?, [String: Any])]) throws -> (ReplayReport, RecordingAudit) {
        let model = Picking(plan)
        let clear = pendingClear
        let audit = RecordingAudit()
        audit.host = h
        let asking = Asking(model) { clear?() }
        let r = Replayer(task: task, inputs: try makeInputs(task), host: h, gate: ApprovalGate(source: ScriptedApproval([]), out: { _ in }),
                         ceiling: 2, audit: audit, recovery: asking, recoveryPolicy: RecoveryPolicy(classification: "official-closed"), log: { _ in })
        return (r.run(), audit)
    }

    /// Wraps the stub so the page changes after the request was built and before the answer is checked.
    final class Asking: RecoverySource {
        let inner: RecoveryReplayTests.PickingModel
        let after: () -> Void
        init(_ m: RecoveryReplayTests.PickingModel, after: @escaping () -> Void) { inner = m; self.after = after }
        func ask(_ request: [String: Any]) -> [String: Any]? { let a = inner.ask(request); after(); return a }
    }

    func assertRefusedUntyped(_ h: FakeHost, _ r: ReplayReport, _ audit: RecordingAudit, _ message: String, file: StaticString = #filePath, line: UInt = #line) {
        guard case .diverged = r.outcome else { return XCTFail("\(r.outcome)", file: file, line: line) }
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("set:") }, message, file: file, line: line)
        XCTAssertTrue(audit.kinds.contains(.stepDiverged), file: file, line: line)
        XCTAssertFalse(audit.kinds.contains(.recovered), file: file, line: line)
    }

    /// s1 names the field by role and dom id only, so it is not gated by its label; the live field's label reads like a commit.
    func unlabelledTarget(_ extra: ((inout [[String: Any]]) -> Void)? = nil) throws -> ReplayTask {
        try makeTask { t in
            steps(&t) { s in
                s[0]["target"] = ["role": "AXTextField", "dom_id": "full-name"]
                extra?(&s)
            }
        }
    }

    // MARK: the three guards in check

    func testALiveFieldThatReadsLikeACommitIsRefused() throws {
        let h = dialogHost(fieldLabel: "Post note")
        let (r, audit) = try run(h, task: try unlabelledTarget(), [("Post note", Self.retype)])
        assertRefusedUntyped(h, r, audit, "recovery typed into a field whose label reads like a commit")
        XCTAssertTrue(audit.events.contains { ($0.shown ?? "").contains("consequential") })
    }

    func testAFieldThatCouldBeAGatedStepsTargetIsRefused() throws {
        // s4 is gated and names a text field labelled like s1's live field. s1 itself is ungated.
        let t = try unlabelledTarget { s in
            s.append(["id": "s4", "say": "Type into the same field", "app": "chrome", "action": "set_value",
                      "target": ["role": "AXTextField", "label": "Full name"],
                      "value": ["input": "full_name"], "expect": [["kind": "value_equals", "input": "full_name"]], "consequential": "yes",
                      "approval": ["summary": "Change the name to {full_name}", "undoable": true]])
        }
        let h = dialogHost(fieldLabel: "Full name")
        let (r, audit) = try run(h, task: t, [("Full name", Self.retype)])
        assertRefusedUntyped(h, r, audit, "recovery typed into a field a gated step may target")
        XCTAssertTrue(audit.events.contains { ($0.shown ?? "").contains("needs approval") })
    }

    func testAFieldThatIsNotTheStepsOwnIsRefused() throws {
        // The answer carries s1's own input but points at the Email field.
        let h = dialogHost(fieldLabel: "Full name")
        let (r, audit) = try run(h, task: try makeTask(), [("Email", Self.retype)])
        assertRefusedUntyped(h, r, audit, "recovery typed s1's input into another field")
        XCTAssertTrue(audit.events.contains { ($0.shown ?? "").contains("step's own field") })
    }

    // MARK: the window is looked at again after a pause

    /// The page wipes Full name when it is first typed into, so the step diverges after acting and recovery
    /// retypes it. The pause is read just before recovery acts (the third read of the shell's input after the answer
    /// arrives); while it holds, the page changes.
    func pausedRecovery(whileHeld change: @escaping (FakeHost) -> Void) throws -> (FakeHost, ReplayReport, RecordingAudit, held: Int) {
        let h = FakeHost()
        h.tree = provisioningForm()
        var typed = 0
        h.onSet = { n, h in if n.domId == "full-name" { typed += 1; if typed == 1 { h.fields["full-name"] = "" } } }
        h.onPress = { n, h in if n.domId == "create" { h.tree = createdPage() } }
        let model = Picking([("Full name", Self.retype)])
        var asked = false, polls = 0, held = 0
        let asking = Asking(model) { asked = true }
        let control = RunControl(poll: {
            guard asked else { return nil }
            polls += 1
            return polls == 3 ? Self.pauseLine : nil
        }, block: { held += 1; change(h); return Self.resumeLine })
        let t = try makeTask()
        let audit = RecordingAudit()
        audit.host = h
        let r = Replayer(task: t, inputs: try makeInputs(t), host: h, gate: ApprovalGate(source: ScriptedApproval(["y"]), out: { _ in }),
                         ceiling: 2, audit: audit, control: control, recovery: asking,
                         recoveryPolicy: RecoveryPolicy(classification: "official-closed"), log: { _ in })
        return (h, r.run(), audit, held)
    }

    func testAFieldThatWentAwayWhileTheRunWasPausedIsNotTypedInto() throws {
        let (h, r, audit, held) = try pausedRecovery { h in
            let f = provisioningForm()
            h.tree = UINode(role: f.role, label: f.label, children: [UINode(role: "AXWebArea", label: "New staff account",
                children: f.children[0].children.filter { $0.domId != "full-name" })])
        }
        XCTAssertEqual(held, 1, "the pause was read once, just before the act")
        guard case .diverged = r.outcome else { return XCTFail("\(r.outcome)") }
        XCTAssertEqual(h.actions.filter { $0 == "set:full-name" }.count, 1, "recovery typed into a field that went away during the pause")
        XCTAssertTrue(audit.kinds.contains(.stepDiverged))
    }

    func testAFieldThatBecameAGatedLookAlikeWhileTheRunWasPausedIsNotTypedInto() throws {
        let (h, r, audit, _) = try pausedRecovery { h in
            let f = provisioningForm()
            h.tree = UINode(role: f.role, label: f.label, children: [UINode(role: "AXWebArea", label: "New staff account",
                children: f.children[0].children.map { $0.domId == "full-name" ? UINode(role: $0.role, label: "Post note", domId: $0.domId) : $0 })])
        }
        guard case .diverged = r.outcome else { return XCTFail("\(r.outcome)") }
        XCTAssertEqual(h.actions.filter { $0 == "set:full-name" }.count, 1)
        XCTAssertTrue(audit.kinds.contains(.stepDiverged))
    }

    func testARunPausedAndResumedWithTheWindowUnchangedStillRecovers() throws {
        let (h, r, audit, held) = try pausedRecovery { _ in }
        XCTAssertEqual(held, 1)
        XCTAssertEqual(r.outcome, .finished)
        XCTAssertEqual(h.actions.filter { $0 == "set:full-name" }.count, 2)
        XCTAssertEqual(audit.kinds.filter { $0 == .recovered }.count, 1)
    }

    /// A Stop the officer sends while the window is read, the answer checked or the `recovered` record written
    /// (here: it arrives as the record is written) is honoured before recovery types.
    func testAStopSentAfterTheRecordAndBeforeTheActIsHonoured() throws {
        let h = FakeHost()
        h.tree = provisioningForm()
        var typed = 0
        h.onSet = { n, h in if n.domId == "full-name" { typed += 1; if typed == 1 { h.fields["full-name"] = "" } } }
        h.onPress = { n, h in if n.domId == "create" { h.tree = createdPage() } }
        let audit = RecordingAudit()
        audit.host = h
        let control = RunControl(poll: { audit.kinds.contains(.recovered) ? #"{"jsonrpc":"2.0","method":"replay.stop"}"# : nil })
        let t = try makeTask()
        let r = Replayer(task: t, inputs: try makeInputs(t), host: h, gate: ApprovalGate(source: ScriptedApproval(["y"]), out: { _ in }),
                         ceiling: 2, audit: audit, control: control, recovery: Picking([("Full name", Self.retype)]),
                         recoveryPolicy: RecoveryPolicy(classification: "official-closed"), log: { _ in })
        let report = r.run()
        guard case .stopped = report.outcome else { return XCTFail("\(report.outcome)") }
        XCTAssertTrue(audit.kinds.contains(.recovered), "the stop came after the record")
        XCTAssertEqual(h.actions.filter { $0 == "set:full-name" }.count, 1, "recovery typed after the stop was sent")
    }
}
