import CryptoKit
import Foundation

/// Checks an audit trail export from the shell's store (TD 7.2). The export is JSON lines: first a control
/// line `{anchor_seq, anchor_hash, head_seq, head_hash}`, then one object per record in seq order.
/// The hash is the shell store's (`audit_hash` in shell/src-tauri/src/store.rs): SHA-256 over
/// length-prefixed fields with a presence byte. A fixture made by that store is checked in the tests, so
/// the two implementations cannot drift apart unnoticed.
///
/// What this proves: only that the export is consistent with itself. The hashes use no secret and the export
/// is plain text, so anyone who holds it can edit or drop records, or cut its tail, then recompute the hashes,
/// rewrite the control line and pass. No store key is needed. A pass does not show that the export matches
/// what was written. The live store has limits too (decision 0007): a key holder can rewrite the trail, and
/// someone with access to its files can restore an older copy or delete it. The off-device anchor is the
/// central copy (#29), which is not built; records changed before their first sync are outside what it can show.
public enum AuditVerifier {
    public enum Verdict: Equatable {
        case ok(records: Int)
        /// The chain breaks at this sequence number: the record was edited, or is missing (the number the
        /// chain expected next), or the trail ends before its recorded head.
        case broken(seq: Int64, why: String)
        case unreadable(String)
    }

    static let zeros = String(repeating: "0", count: 64)

    public static func verify(lines: [String]) -> Verdict {
        var it = lines.filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.makeIterator()
        guard let first = it.next(), let meta = object(first), !meta.repeated, meta.fields.count == 4,
              let anchorSeq = int(meta.fields["anchor_seq"]), let anchorHash = str(meta.fields["anchor_hash"]),
              let headSeq = int(meta.fields["head_seq"]), let headHash = str(meta.fields["head_hash"]) else {
            return .unreadable("the first line must hold anchor_seq, anchor_hash, head_seq and head_hash, once each, and nothing else")
        }
        var (nextSeq, overflow) = anchorSeq.addingReportingOverflow(1)
        if overflow { return .unreadable("anchor_seq is too large") }
        var nextPrev = anchorHash
        var count = 0
        while let line = it.next() {
            guard let parsed = object(line), case let r = parsed.fields, let seq = int(r["seq"]), let at = int(r["at"]),
                  let officer = str(r["officer"]), let event = str(r["event"]),
                  let prev = str(r["prev_hash"]), let hash = str(r["hash"]) else {
                return .unreadable("record \(count + 1) is not a complete audit record")
            }
            // Nothing may be added, and no key may appear twice (readers disagree on which one wins).
            if parsed.repeated || !Set(r.keys).isSubset(of: knownKeys) {
                return .broken(seq: seq, why: "record \(seq) was edited")
            }
            // A field of the wrong type must not read as "absent": that would let an edit hide.
            for k in ["task", "run", "step", "shown"] where r[k] != nil && r[k] != .null && str(r[k]) == nil {
                return .broken(seq: seq, why: "record \(seq) was edited")
            }
            if r["item"] != nil, r["item"] != .null, int(r["item"]) == nil {
                return .broken(seq: seq, why: "record \(seq) was edited")
            }
            let calc = hashOf(prev: prev, at: at, officer: officer, event: event, task: str(r["task"]), run: str(r["run"]),
                              item: int(r["item"]), step: str(r["step"]), shown: str(r["shown"]))
            if seq != nextSeq { return .broken(seq: nextSeq, why: "record \(nextSeq) is missing or out of order") }
            if prev != nextPrev { return .broken(seq: seq, why: "record \(seq) does not follow the one before it") }
            if calc != hash { return .broken(seq: seq, why: "record \(seq) was edited") }
            (nextSeq, overflow) = nextSeq.addingReportingOverflow(1)
            if overflow { return .unreadable("record \(count + 1) has a seq that is too large") }
            nextPrev = hash
            count += 1
        }
        if nextSeq - 1 != headSeq || nextPrev != headHash {
            return .broken(seq: nextSeq, why: "the trail ends at \(nextSeq - 1) but its head is \(headSeq)")
        }
        return .ok(records: count)
    }

    static func hashOf(prev: String, at: Int64, officer: String, event: String, task: String?, run: String?,
                       item: Int64?, step: String?, shown: String?) -> String {
        var h = SHA256()
        func put(_ s: String?) {
            guard let s else { h.update(data: Data([0])); return }
            h.update(data: Data([1]))
            let n = UInt64(s.utf8.count).bigEndian
            withUnsafeBytes(of: n) { h.update(bufferPointer: $0) }
            h.update(data: Data(s.utf8))
        }
        put(prev); put(String(at)); put(officer); put(event)
        put(task); put(run); put(step); put(shown)
        put(item.map { String($0) })
        return h.finalize().map { String(format: "%02x", $0) }.joined()
    }

    private static let knownKeys: Set<String> = ["seq", "at", "officer", "event", "task", "run", "item", "step", "shown", "prev_hash", "hash"]
    private static func int(_ v: Value?) -> Int64? {
        if case .int(let n) = v { return n }
        return nil
    }
    private static func str(_ v: Value?) -> String? {
        if case .string(let s) = v { return s }
        return nil
    }

    enum Value: Equatable { case string(String), int(Int64), null }
    struct Object {
        var fields: [String: Value] = [:]
        /// A key appeared more than once; `fields` holds its first value.
        var repeated = false
    }

    /// One flat JSON object and nothing after it, or nil. Values are strings, whole numbers that fit in 64
    /// bits, or null: all the store writes. Foundation's parser is not used because it drops a U+FEFF at the
    /// start of a string and accepts a trailing comma, so it can read a line differently from other readers.
    static func object(_ line: String) -> Object? {
        let s = Array(line.unicodeScalars)
        var i = 0
        func space() {
            while i < s.count, s[i] == " " || s[i] == "\t" || s[i] == "\r" || s[i] == "\n" { i += 1 }
        }
        func take(_ c: Unicode.Scalar) -> Bool {
            guard i < s.count, s[i] == c else { return false }
            i += 1
            return true
        }
        /// The four hex digits of a `\u` escape.
        func hex4() -> UInt32? {
            var n: UInt32 = 0
            for _ in 0..<4 {
                guard i < s.count, s[i].isASCII, let d = Character(s[i]).hexDigitValue else { return nil }
                n = n * 16 + UInt32(d)
                i += 1
            }
            return n
        }
        func string() -> String? {
            guard take("\"") else { return nil }
            var out = String.UnicodeScalarView()
            while i < s.count {
                let c = s[i]
                i += 1
                if c == "\"" { return String(out) }
                if c.value < 0x20 { return nil }
                if c != "\\" { out.append(c); continue }
                guard i < s.count else { return nil }
                let e = s[i]
                i += 1
                switch e {
                case "\"", "\\", "/": out.append(e)
                case "b": out.append("\u{8}")
                case "f": out.append("\u{C}")
                case "n": out.append("\n")
                case "r": out.append("\r")
                case "t": out.append("\t")
                case "u":
                    guard var n = hex4() else { return nil }
                    if (0xD800...0xDBFF).contains(n) {
                        guard take("\\"), take("u"), let low = hex4(), (0xDC00...0xDFFF).contains(low) else { return nil }
                        n = 0x10000 + (n - 0xD800) << 10 + (low - 0xDC00)
                    }
                    guard let u = Unicode.Scalar(n) else { return nil }   // a low surrogate on its own
                    out.append(u)
                default: return nil
                }
            }
            return nil
        }
        func integer() -> Int64? {
            var text = String.UnicodeScalarView()
            if take("-") { text.append("-") }
            let first = i
            while i < s.count, ("0"..."9").contains(s[i]) { text.append(s[i]); i += 1 }
            // No leading zero. A fraction or an exponent is left over, so the object does not close.
            guard i > first, s[first] != "0" || i == first + 1 else { return nil }
            return Int64(String(text))
        }
        func value() -> Value? {
            if i < s.count, s[i] == "\"" { return string().map(Value.string) }
            if take("n") { return take("u") && take("l") && take("l") ? .null : nil }
            return integer().map(Value.int)
        }

        var o = Object()
        space()
        guard take("{") else { return nil }
        space()
        if !take("}") {
            repeat {
                space()
                guard let key = string() else { return nil }
                space()
                guard take(":") else { return nil }
                space()
                guard let v = value() else { return nil }
                if o.fields[key] == nil { o.fields[key] = v } else { o.repeated = true }
                space()
            } while take(",")
            guard take("}") else { return nil }
        }
        space()
        return i == s.count ? o : nil
    }
}
