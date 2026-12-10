import XCTest
@testable import ExecutorCore

/// Records every audit event, and can be told to refuse some.
final class RecordingAudit: AuditSink {
    var events: [AuditEvent] = []
    var failOn: Set<AuditEventKind> = []
    /// What the app had been told to do when each record was written (to prove the record comes first).
    var actionsSeen: [Int] = []
    var host: FakeHost?
    func record(_ e: AuditEvent) -> Bool {
        if failOn.contains(e.kind) { return false }
        events.append(e)
        actionsSeen.append(host?.actions.count ?? 0)
        return true
    }
    var kinds: [AuditEventKind] { events.map(\.kind) }
}

final class AuditVerifierTests: XCTestCase {
    /// Written by the shell's store (shell/src-tauri/tests/audit.rs keeps it in step), so this is the
    /// Rust hash checked by the Swift one.
    func fixture() throws -> [String] {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("fixtures/audit/trail.jsonl")
        return try String(contentsOf: url, encoding: .utf8).components(separatedBy: "\n")
    }

    func testTheStoresOwnTrailPasses() throws {
        XCTAssertEqual(AuditVerifier.verify(lines: try fixture()), .ok(records: 5))
    }

    func testAnEditedRecordFailsAndNamesItsSeq() throws {
        var l = try fixture()
        l[2] = l[2].replacingOccurrences(of: "Test Person", with: "Test Persoo")
        guard case .broken(let seq, _) = AuditVerifier.verify(lines: l) else { return XCTFail("must fail") }
        XCTAssertEqual(seq, 2)
        for field in ["officer", "event", "task", "run", "step", "item", "at"] {
            var m = try fixture()
            let before = m[3]
            m[3] = m[3].replacingOccurrences(of: "\"\(field)\":", with: "\"\(field)\":\"x\",\"\(field)_old\":")
            XCTAssertNotEqual(before, m[3], field)
            if case .broken(let s, _) = AuditVerifier.verify(lines: m) { XCTAssertEqual(s, 3, field) }
            else if case .unreadable = AuditVerifier.verify(lines: m) { /* a type change is unreadable, also a failure */ }
            else { XCTFail("\(field) edit passed") }
        }
    }

    func testNumbersThatOnlyLookLikeTheOriginalFail() throws {
        for (from, to) in [("\"at\":1700000005", "\"at\":1700000005.9"), ("\"at\":1700000005", "\"at\":1700000005e0"),
                           ("\"seq\":2", "\"seq\":2.7"), ("\"seq\":2", "\"seq\":2.0")] {
            var l = try fixture()
            XCTAssertTrue(l[2].contains(from), from)
            l[2] = l[2].replacingOccurrences(of: from, with: to)
            if case .ok = AuditVerifier.verify(lines: l) { XCTFail("\(to) passed") }
        }
    }

    func testAnExtraOrRepeatedKeyFails() throws {
        for tail in [",\"note\":\"hi\"}", ",\"officer\":\"Mallory\"}"] {
            var l = try fixture()
            l[2] = String(l[2].dropLast()) + tail
            guard case .broken(let seq, _) = AuditVerifier.verify(lines: l) else { return XCTFail(tail) }
            XCTAssertEqual(seq, 2)
        }
    }

    func testARepeatedKeyIsFoundHoweverItIsWritten() throws {
        // Each repeat is a second `shown`: with a space, tab, return or newline before the colon, or with
        // a letter of the name written as a JSON escape.
        let names = ["\"shown\" :", "\"shown\"\t:", "\"shown\"\r:", "\"shown\"\n:", "\"\\u0073hown\":", "\"show\\u006E\" :"]
        for name in names {
            // Before the real one and after it: a reader may keep either.
            for first in [true, false] {
                var l = try fixture()
                let extra = name + "\"Someone Else\""
                l[2] = first ? "{" + extra + "," + String(l[2].dropFirst()) : String(l[2].dropLast()) + "," + extra + "}"
                // Whichever copy the parser keeps, the record must be refused for the repeat itself.
                XCTAssertEqual(AuditVerifier.verify(lines: l), .broken(seq: 2, why: "record 2 was edited"), "\(name) first=\(first)")
            }
        }
    }

    func testARepeatThatDoesNotChangeTheHashIsStillRefused() throws {
        // The repeat holds the true value, so every hash still matches: only the key check can see it.
        let shown = "\"Create a staff account for Test Person (test.person@example.test), Teacher at Test School\""
        for name in ["\"shown\" :", "\"shown\"\n:", "\"\\u0073hown\":"] {
            var l = try fixture()
            XCTAssertTrue(l[2].contains(shown))
            l[2] = String(l[2].dropLast()) + "," + name + shown + "}"
            XCTAssertEqual(AuditVerifier.verify(lines: l), .broken(seq: 2, why: "record 2 was edited"), name)
        }
    }

    func testAKeyNameInsideAValueIsNotARepeat() throws {
        // The fixture's own quoted text, and a key-like string in a value, must not count as keys.
        let o = AuditVerifier.object(#"{"a":"\"a\" : 1","b" : "{\"a\":1}","c":"x\\"}"#)
        XCTAssertEqual(o?.fields.keys.sorted(), ["a", "b", "c"])
        XCTAssertEqual(o?.repeated, false)
    }

    func testStringEscapesReadAsTheStoreWouldWriteThem() throws {
        let escaped = AuditVerifier.object(#"{"a":"\ud83d\ude00 \u00e4\/\b\f\n\r\t\u0000\uFEFF","b":-12,"c":null}"#)
        XCTAssertEqual(escaped?.fields["a"], .string("\u{1F600} \u{E4}/\u{8}\u{C}\n\r\t\u{0}\u{FEFF}"))
        XCTAssertEqual(escaped?.fields["b"], .int(-12))
        XCTAssertEqual(escaped?.fields["c"], .null)
        XCTAssertEqual(AuditVerifier.object(" { } \r")?.fields.count, 0)
        // The hash is over the decoded text, so an escape and the raw character are the same record.
        var l = try fixture()
        XCTAssertTrue(l[3].contains("\u{4E2D}"))
        l[3] = l[3].replacingOccurrences(of: "\u{4E2D}", with: "\\u4e2d")
        XCTAssertEqual(AuditVerifier.verify(lines: l), .ok(records: 5))
    }

    func testWhatIsNotOneFlatStrictObjectIsRefused() {
        for bad in [#"{"a":"\ud800"}"#, #"{"a":"\udc00"}"#, #"{"a":"\ud800\u0041"}"#, #"{"a":"\u+041"}"#, #"{"a":"\x"}"#,
                    "{\"a\":\"\t\"}", #"{"a":"x}"#, #"{"a":01}"#, #"{"a":-}"#, #"{"a":1.0}"#, #"{"a":true}"#, #"{"a":nul}"#,
                    #"{"a":{}}"#, #"{"a":[]}"#, #"{"a":1,}"#, #"{,}"#, #"{"a":1}x"#, #"{"a":1}{}"#, "\u{FEFF}{}", #"{"a" 1}"#, ""] {
            XCTAssertNil(AuditVerifier.object(bad), bad)
        }
    }

    /// Foundation's JSON parser drops a U+FEFF at the start of a string; other readers keep it.
    func testALeadingFEFFInAKeyOrValueIsNotDropped() throws {
        let raw = "\u{FEFF}", escaped = "\\uFEFF"
        for mark in [raw, escaped] {
            for (from, to) in [("\"officer\":", "\"\(mark)officer\":"), ("\"officer\":\"", "\"officer\":\"\(mark)"),
                               ("\"shown\":\"", "\"shown\":\"\(mark)")] {
                var l = try fixture()
                XCTAssertTrue(l[2].contains(from), from)
                l[2] = l[2].replacingOccurrences(of: from, with: to)
                if case .ok = AuditVerifier.verify(lines: l) { XCTFail("\(to) passed, raw=\(mark == raw)") }
            }
            var control = try fixture()
            control[0] = control[0].replacingOccurrences(of: "\"head_seq\":", with: "\"\(mark)head_seq\":")
            if case .ok = AuditVerifier.verify(lines: control) { XCTFail("control line key passed, raw=\(mark == raw)") }
        }
    }

    func testAControlLineWithAnExtraOrRepeatedKeyIsUnreadable() throws {
        for tail in [",\"note\":\"hi\"}", ",\"head_seq\":5}", ",\"head_seq\":4}", ",\"\\u0068ead_seq\":5}"] {
            var l = try fixture()
            l[0] = String(l[0].dropLast()) + tail
            guard case .unreadable = AuditVerifier.verify(lines: l) else { return XCTFail(tail) }
        }
    }

    func testASequenceNumberAtTheLimitIsUnreadableNotACrash() throws {
        let f = try fixture()
        let max = String(Int64.max)
        for bad in [max, "9223372036854775808", "1e2"] {
            var l = f
            XCTAssertTrue(l[0].contains("\"anchor_seq\":0"))
            l[0] = l[0].replacingOccurrences(of: "\"anchor_seq\":0", with: "\"anchor_seq\":\(bad)")
            guard case .unreadable = AuditVerifier.verify(lines: l) else { return XCTFail("anchor_seq \(bad)") }
        }
        // A record that holds the largest number and otherwise follows the anchor: `seq` is not hashed.
        var l = [f[0], f[1]]
        l[0] = l[0].replacingOccurrences(of: "\"anchor_seq\":0", with: "\"anchor_seq\":\(Int64.max - 1)")
        XCTAssertTrue(l[1].contains("\"seq\":1,"))
        l[1] = l[1].replacingOccurrences(of: "\"seq\":1,", with: "\"seq\":\(max),")
        guard case .unreadable = AuditVerifier.verify(lines: l) else { return XCTFail("record seq \(max)") }
    }

    func testATrailingCommaFails() throws {
        for line in [0, 2] {
            for tail in [",}", " , }"] {
                var l = try fixture()
                l[line] = String(l[line].dropLast()) + tail
                if case .ok = AuditVerifier.verify(lines: l) { XCTFail("line \(line) \(tail) passed") }
            }
        }
    }

    func testDeletingAMiddleRecordAndRenumberingFails() throws {
        // `seq` is not hashed, so only the `prev_hash` link can see this edit.
        var l = try fixture()
        l.remove(at: 3)
        for (line, from, to) in [(3, "\"seq\":4", "\"seq\":3"), (4, "\"seq\":5", "\"seq\":4"), (0, "\"head_seq\":5", "\"head_seq\":4")] {
            XCTAssertTrue(l[line].contains(from), from)
            l[line] = l[line].replacingOccurrences(of: from, with: to)
        }
        XCTAssertEqual(AuditVerifier.verify(lines: l), .broken(seq: 3, why: "record 3 does not follow the one before it"))
    }

    func testARemovedRecordFailsAndNamesTheMissingSeq() throws {
        let f = try fixture()
        for (drop, named) in [(1, 1), (3, 3), (5, 5)] as [(Int, Int64)] {
            var l = f
            l.remove(at: drop)   // line 0 is the control line, so line n is record n
            guard case .broken(let seq, _) = AuditVerifier.verify(lines: l) else { return XCTFail("record \(drop)") }
            XCTAssertEqual(seq, named, "removing record \(drop)")
        }
    }

    func testAnAppendedOrSwappedOrEmptyTrailFails() throws {
        let f = try fixture()
        var swapped = f
        swapped.swapAt(2, 3)
        if case .ok = AuditVerifier.verify(lines: swapped) { XCTFail("swap passed") }
        var doubled = f
        doubled.insert(f[2], at: 3)
        if case .ok = AuditVerifier.verify(lines: doubled) { XCTFail("duplicate passed") }
        if case .ok = AuditVerifier.verify(lines: []) { XCTFail("nothing passed") }
        // A wiped trail: control line only, which still names a head.
        if case .ok = AuditVerifier.verify(lines: [f[0]]) { XCTFail("wipe passed") }
    }
}

final class TerminalReplayPolicyTests: XCTestCase {
    func testAReleaseBuildRefusesTerminalReplay() {
        XCTAssertNotNil(TerminalReplayPolicy.refusal(debugBuild: false))
        XCTAssertNil(TerminalReplayPolicy.refusal(debugBuild: true), "the harness runs a debug build")
    }
}

final class CardHardeningTests: XCTestCase {
    func testConstantsAreShownWithTheFieldEachGoesInto() throws {
        let t = try makeTask { steps(&$0) { s in
            s.insert(["id": "s0", "say": "Type Role", "app": "chrome", "action": "set_value",
                      "target": ["role": "AXTextField", "label": "Role", "dom_id": "role"],
                      "value": ["constant": "Teacher", "confirmed_no_personal_data": true], "expect": [["kind": "value_equals", "constant": "Teacher", "confirmed_no_personal_data": true]], "consequential": "no"], at: 0)
        } }
        let out = ApprovalGate.card(step: t.steps[3], task: t, inputs: try makeInputs(t), target: createButton)
        XCTAssertTrue(out.contains("into Role: \"Teacher\""), out)
    }

    func testValuesAreHiddenWhenOutputIsNotATerminal() throws {
        let t = try makeTask(), i = try makeInputs(t, name: "Mei Ling", email: "mei@x.example.test")
        var printed = ""
        let g = ApprovalGate(source: ScriptedApproval(["n"]), out: { printed += $0 + "\n" }, showValues: false)
        _ = g.request(step: t.steps[2], task: t, inputs: i, target: createButton)
        XCTAssertFalse(printed.contains("Mei Ling"))
        XCTAssertFalse(printed.contains("mei@x"))
        XCTAssertTrue(printed.contains("<hidden>"))
        XCTAssertTrue(printed.contains("Will do: press"), "the action is still shown")
    }

    func testTaskTextCannotReachTheLogWithEscapes() throws {
        let t = try makeTask { steps(&$0) { $0[0]["say"] = "Type\u{1B}[2J name"; $0[0]["id"] = "s1\u{1B}[2K" } }
        let h = FakeHost(); h.tree = provisioningForm()
        h.onPress = { n, h in if n.domId == "create" { h.tree = createdPage() } }
        var lines: [String] = []
        let r = Replayer(task: t, inputs: try makeInputs(t), host: h, gate: ApprovalGate(source: ScriptedApproval(["n"]), out: { _ in }), log: { lines.append($0) })
        _ = r.run()
        XCTAssertFalse(lines.joined().contains("\u{1B}"))
        XCTAssertTrue(lines.joined().contains("\\u{1B}"))
    }

    func testTheCardAsJSONCarriesEverythingTheShellShows() throws {
        let t = try makeTask(), i = try makeInputs(t)
        let j = ApprovalGate.makeCard(step: t.steps[2], task: t, inputs: i, target: createButton).json
        XCTAssertEqual(j["app"] as? String, "com.google.Chrome")
        XCTAssertEqual(j["undoable_claim"] as? Bool, false)
        XCTAssertEqual(j["summary"] as? String, "Create an account for Aiden Tan (a@x.example.test)")
        XCTAssertEqual((j["inputs"] as? [[String: String]])?.count, 2)
        XCTAssertTrue((j["will_do"] as? String ?? "").contains("press"))
    }
}

final class ReplayAuditTests: XCTestCase {
    func host() -> FakeHost {
        let h = FakeHost()
        h.tree = provisioningForm()
        h.onPress = { n, h in if n.domId == "create" { h.tree = createdPage() } }
        return h
    }

    func run(_ answers: [String?], audit: RecordingAudit, host h: FakeHost) throws -> ReplayReport {
        audit.host = h
        let t = try makeTask()
        let gate = ApprovalGate(source: ScriptedApproval(answers), out: { _ in })
        return Replayer(task: t, inputs: try makeInputs(t), host: h, gate: gate, audit: audit, log: { _ in }).run()
    }

    func testAnApprovedRunRecordsStartApprovalWithValuesAndFinish() throws {
        let a = RecordingAudit(), h = host()
        let rep = try run(["y"], audit: a, host: h)
        XCTAssertEqual(rep.outcome, .finished)
        XCTAssertEqual(a.kinds, [.runStarted, .approved, .runFinished])
        let approved = a.events[1]
        XCTAssertEqual(approved.step, "s3")
        XCTAssertTrue(approved.shown?.contains("Create an account for Aiden Tan (a@x.example.test)") ?? false, "decision 0005: the values are kept")
        XCTAssertTrue(approved.shown?.contains("Task claims it can be undone (not checked): no") ?? false)
        XCTAssertEqual(a.events[2].shown, "finished")
    }

    func testTheApprovalIsRecordedBeforeTheActionHappens() throws {
        let a = RecordingAudit(), h = host()
        _ = try run(["y"], audit: a, host: h)
        // s1 and s2 had typed (2 actions) when the approval was written; the press (3rd) came after.
        XCTAssertEqual(a.actionsSeen[1], 2)
        XCTAssertEqual(h.actions.count, 3)
    }

    func testARejectionIsRecordedAndNothingIsPressed() throws {
        let a = RecordingAudit(), h = host()
        let rep = try run(["n"], audit: a, host: h)
        XCTAssertEqual(rep.outcome, .notApproved(step: "s3"))
        XCTAssertEqual(a.kinds, [.runStarted, .rejected, .runFinished])
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") })
        XCTAssertEqual(a.events[2].shown, "not_approved")
    }

    func testARejectedRecordCarriesNoValues() throws {
        // Decision 0005: only `approved` carries the card. A rejection writes none of it (#96).
        let a = RecordingAudit(), h = host()
        _ = try run(["n"], audit: a, host: h)
        let rejected = try XCTUnwrap(a.events.first { $0.kind == .rejected })
        XCTAssertNil(rejected.shown)
    }

    func testNoAnswerIsARejectionToo() throws {
        let a = RecordingAudit(), h = host()
        let rep = try run([nil], audit: a, host: h)
        XCTAssertEqual(rep.outcome, .notApproved(step: "s3"))
        XCTAssertEqual(a.kinds, [.runStarted, .rejected, .runFinished])
    }

    func testIfTheApprovalCannotBeRecordedNothingIsPressed() throws {
        let a = RecordingAudit(), h = host()
        a.failOn = [.approved]
        let rep = try run(["y"], audit: a, host: h)
        guard case .diverged(let step, let why) = rep.outcome else { return XCTFail("must stop") }
        XCTAssertEqual(step, "s3")
        XCTAssertTrue(why.contains("audit"))
        XCTAssertFalse(rep.interfaceChanged, "an audit write failure is not an interface change")
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") })
        XCTAssertEqual(a.kinds, [.runStarted, .stepDiverged, .runFinished])
    }

    func testIfTheRunCannotBeRecordedAtAllNothingIsDone() throws {
        let a = RecordingAudit(), h = host()
        a.failOn = [.runStarted]
        let rep = try run(["y"], audit: a, host: h)
        guard case .refused = rep.outcome else { return XCTFail("must refuse") }
        XCTAssertTrue(h.actions.isEmpty)
    }

    func testADivergenceIsRecordedWithItsStep() throws {
        let a = RecordingAudit(), h = host()
        h.tree = createdPage()   // the form is not there
        let t = try makeTask()
        let r = Replayer(task: t, inputs: try makeInputs(t), host: h, gate: ApprovalGate(source: ScriptedApproval(["y"]), out: { _ in }),
                         ceiling: 1, audit: a, log: { _ in })
        _ = r.run()
        XCTAssertEqual(a.kinds, [.runStarted, .stepDiverged, .runFinished])
        XCTAssertEqual(a.events[1].step, "s1")
        XCTAssertEqual(a.events[2].shown, "diverged")
    }

    func testNoRunValueReachesAnyRecordExceptTheApprovedCard() throws {
        let a = RecordingAudit(), h = host()
        _ = try run(["n"], audit: a, host: h)
        // The executor sends the card with both answers; the shell keeps its own copy for a yes and none for a no.
        // The other events never carry values.
        for e in a.events where e.kind != .rejected && e.kind != .approved {
            XCTAssertFalse((e.shown ?? "").contains("Aiden"))
        }
    }
}

/// The shell side of the conversation, played by a closure that answers each request the executor writes.
final class RPCReplayTests: XCTestCase {
    struct Shell {
        var approve: (Any?) -> Any? = { _ in true }
        var auditResult: (String) -> [String: Any]? = { _ in ["seq": 1] }
        var endAtApproval = false
    }

    func session(shell: Shell, task: [String: Any]? = nil, host h: FakeHost) throws -> (out: [[String: Any]], audit: [[String: Any]]) {
        var out: [String] = []
        var queue: [String] = []
        let start: [String: Any] = ["jsonrpc": "2.0", "id": 1, "method": "replay.start",
                                    "params": ["task": task ?? taskJSON(), "inputs": ["full_name": "Aiden Tan", "email": "a@x.example.test"]]]
        queue.append(String(decoding: try JSONSerialization.data(withJSONObject: start), as: UTF8.self))
        var seqn = 0
        RPC.serve(input: {
            if !queue.isEmpty { return queue.removeFirst() }
            guard let last = out.last, let o = RPC.parse(last), let method = o["method"] as? String, let id = o["id"] else { return nil }
            if method == "approval.request" {
                if shell.endAtApproval { return nil }
                return RPC.encode(["jsonrpc": "2.0", "id": id, "result": ["approved": shell.approve(o)!]])
            }
            seqn += 1
            let p = o["params"] as? [String: Any]
            if let r = shell.auditResult(p?["event"] as? String ?? "") { return RPC.encode(["jsonrpc": "2.0", "id": id, "result": r]) }
            return RPC.encode(["jsonrpc": "2.0", "id": id, "error": ["code": -32000, "message": "no"]])
        }, output: { out.append($0) }, hostFactory: { _, _ in h })
        let parsed = out.compactMap(RPC.parse)
        return (parsed, parsed.filter { $0["method"] as? String == "audit.append" })
    }

    func host() -> FakeHost {
        let h = FakeHost()
        h.tree = provisioningForm()
        h.onPress = { n, h in if n.domId == "create" { h.tree = createdPage() } }
        return h
    }

    func result(_ out: [[String: Any]]) -> [String: Any]? { out.last { $0["id"] as? Int == 1 }?["result"] as? [String: Any] }

    func testApproveOverRPCRunsTheTaskAndAuditsIt() throws {
        let h = host()
        let (out, audit) = try session(shell: Shell(), host: h)
        XCTAssertEqual(result(out)?["outcome"] as? String, "finished")
        XCTAssertEqual(audit.map { ($0["params"] as? [String: Any])?["event"] as? String }, ["run_started", "approved", "run_finished"])
        let card = out.first { $0["method"] as? String == "approval.request" }
        let c = (card?["params"] as? [String: Any])?["card"] as? [String: Any]
        XCTAssertEqual(c?["summary"] as? String, "Create an account for Aiden Tan (a@x.example.test)")
        XCTAssertEqual(c?["app"] as? String, "com.google.Chrome")
        XCTAssertEqual(c?["undoable_claim"] as? Bool, false)
        // The executor does not name an officer or a run: those are the shell's.
        XCTAssertNil(c?["officer"])
        XCTAssertTrue(h.actions.contains("press:Create account"))
    }

    func testRejectStopsAndPressesNothing() throws {
        let h = host()
        let (out, audit) = try session(shell: Shell(approve: { _ in false }), host: h)
        XCTAssertEqual(result(out)?["outcome"] as? String, "not_approved")
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") })
        XCTAssertTrue(audit.contains { ($0["params"] as? [String: Any])?["event"] as? String == "rejected" })
    }

    func testOnlyTheJSONValueTrueApproves() throws {
        for bad: Any in ["true", "y", 1, "yes", NSNull(), ["approved": true]] {
            let h = host()
            let (out, _) = try session(shell: Shell(approve: { _ in bad }), host: h)
            XCTAssertNotEqual(result(out)?["outcome"] as? String, "finished", "\(bad)")
            XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") }, "\(bad)")
        }
    }

    func testTheShellGoingAwayAtTheApprovalIsNotConsent() throws {
        let h = host()
        let (out, _) = try session(shell: Shell(endAtApproval: true), host: h)
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") })
        // The input ended, so there may be no result line; if there is one, it is not a finish.
        XCTAssertNotEqual(result(out)?["outcome"] as? String, "finished")
    }

    func testAnAuditErrorFromTheShellStopsTheRunBeforeTheAction() throws {
        let h = host()
        let (out, _) = try session(shell: Shell(auditResult: { $0 == "approved" ? nil : ["seq": 1] }), host: h)
        XCTAssertEqual(result(out)?["outcome"] as? String, "diverged")
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") })
    }

    func testAnAuditReplyWithoutASeqIsNotAcknowledgement() throws {
        let h = host()
        let (out, _) = try session(shell: Shell(auditResult: { _ in [:] }), host: h)
        XCTAssertEqual(result(out)?["outcome"] as? String, "refused")
        XCTAssertTrue(h.actions.isEmpty)
    }

    func testABadTaskIsAnErrorBeforeAnythingHappens() throws {
        let h = host()
        var bad = taskJSON()
        bad["format"] = "task/v9"
        let (out, audit) = try session(shell: Shell(), task: bad, host: h)
        XCTAssertNotNil((out.first { $0["id"] as? Int == 1 })?["error"])
        XCTAssertTrue(audit.isEmpty)
        XCTAssertTrue(h.actions.isEmpty)
    }

    func testACardTooBigToKeepIsNotApproved() throws {
        let h = host()
        var t = taskJSON()
        var steps = t["steps"] as! [[String: Any]]
        let i = steps.firstIndex { ($0["consequential"] as? String) == "yes" }!
        var ap = steps[i]["approval"] as? [String: Any] ?? [:]
        ap["summary"] = String(repeating: "x", count: 20_000)
        steps[i]["approval"] = ap
        t["steps"] = steps
        let (out, _) = try session(shell: Shell(), task: t, host: h)
        XCTAssertNotEqual(result(out)?["outcome"] as? String, "finished")
        XCTAssertFalse(h.actions.contains { $0.hasPrefix("press") })
    }

    func testPingStillWorks() {
        XCTAssertNotNil(RPC.handle(line: #"{"jsonrpc":"2.0","id":1,"method":"ping"}"#))
    }
}
