import XCTest
@testable import ExecutorCore

/// The inputs file holds this run's values, so only its owner may read it (issue #76, item 7).
/// Known gap: a file owned by someone else cannot be tested without root; `readOwnerOnly` checks
/// `st_uid == getuid()` and that branch is covered by reading only.
final class InputsFileTests: XCTestCase {
    private var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("inputs-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: dir) }

    private func file(mode: mode_t, body: String = "{\"name\":\"SECRET-VALUE-1234\"}") throws -> String {
        let f = dir.appendingPathComponent("inputs.json").path
        try body.write(toFile: f, atomically: true, encoding: .utf8)
        chmod(f, mode)
        return f
    }

    private func refusal(_ path: String) -> String? {
        do { _ = try RunInputs.readOwnerOnly(path: path); return nil }
        catch { return "\(error)" }
    }

    func testOwnerOnlyFileLoads() throws {
        let f = try file(mode: 0o600)
        XCTAssertEqual(try RunInputs.readOwnerOnly(path: f), Data("{\"name\":\"SECRET-VALUE-1234\"}".utf8))
    }
    func testGroupReadableIsRefused() throws { XCTAssertNotNil(refusal(try file(mode: 0o640))) }
    func testOtherReadableOnlyIsRefused() throws { XCTAssertNotNil(refusal(try file(mode: 0o604))) }
    func testGroupWritableIsRefused() throws { XCTAssertNotNil(refusal(try file(mode: 0o620))) }
    func testWorldReadableIsRefused() throws { XCTAssertNotNil(refusal(try file(mode: 0o644))) }

    func testSymlinkIsRefused() throws {
        let f = try file(mode: 0o600)
        let link = dir.appendingPathComponent("link.json").path
        try FileManager.default.createSymbolicLink(atPath: link, withDestinationPath: f)
        XCTAssertNotNil(refusal(link))
    }
    func testDirectoryIsRefused() { XCTAssertNotNil(refusal(dir.path)) }

    func testNamedPipeIsRefusedWithoutHanging() {
        let p = dir.appendingPathComponent("fifo").path
        XCTAssertEqual(mkfifo(p, 0o600), 0)
        XCTAssertNotNil(refusal(p))
    }

    func testRefusalNamesTheFixAndCarriesNoFileContent() throws {
        let f = try file(mode: 0o644)
        let m = try XCTUnwrap(refusal(f))
        XCTAssertTrue(m.contains("chmod 600"), m)
        XCTAssertTrue(m.contains("inputs.json"), m)
        XCTAssertFalse(m.contains("SECRET-VALUE-1234"), m)
        XCTAssertFalse(m.contains("name"), "no key or value from the file: \(m)")
    }
}
