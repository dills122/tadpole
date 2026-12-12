import Foundation
import XCTest
@testable import TadpoleClient

/// ADR-1.2 and 1.3 (docs/standards/swift-macos-guide.md, section 8): which wire enums tolerate a value the app has
/// not heard of, and which refuse it. The two lists are written out here on purpose. Moving an enum from one to the
/// other is a decision about what the app may do with a value it cannot read, so it has to show in a diff.
final class WireEnumPolicyTests: XCTestCase {
    private func decodeOne<T: Decodable>(_ type: T.Type, _ name: String) throws -> T {
        try JSONDecoder().decode([T].self, from: Data("[\"\(name)\"]".utf8))[0]
    }

    // MARK: Advisory: an unknown value is read as "unrecognized" and keeps its name

    private func assertAdvisory<E: AdvisoryWireEnum>(
        _ type: E.Type, file: StaticString = #filePath, line: UInt = #line
    ) throws {
        let unknown = try decodeOne(E.self, "from_the_future")
        XCTAssertEqual(unknown.unrecognizedName, "from_the_future", file: file, line: line)
        XCTAssertEqual(unknown.rawValue, "from_the_future", "the wire name survives", file: file, line: line)
        let again = try JSONEncoder().encode([unknown])
        XCTAssertEqual(String(decoding: again, as: UTF8.self), "[\"from_the_future\"]", file: file, line: line)
        // Every value the app knows round-trips and is never mistaken for an unrecognized one.
        XCTAssertFalse(E.known.isEmpty, file: file, line: line)
        XCTAssertEqual(Set(E.known.map(\.rawValue)).count, E.known.count, "wire names are unique", file: file, line: line)
        for value in E.known {
            let name = value.rawValue
            XCTAssertEqual(try decodeOne(E.self, name), value, name, file: file, line: line)
            XCTAssertNil(value.unrecognizedName, name, file: file, line: line)
            XCTAssertEqual(E(rawValue: name), value, name, file: file, line: line)
        }
    }

    func testAdvisoryEnumsReadAnUnknownValueAndKeepItsName() throws {
        try assertAdvisory(AttentionKind.self)
        try assertAdvisory(DelegateReason.self)
        try assertAdvisory(PendingReason.self)
        try assertAdvisory(CoverageState.self)
        try assertAdvisory(RegistryState.self)
        try assertAdvisory(ResyncReason.self)
    }

    func testAnUnrecognizedValueIsNotAKnownOne() {
        XCTAssertNotEqual(CoverageState.unrecognized("x"), CoverageState.managed)
        XCTAssertEqual(CoverageState.unrecognized("x"), CoverageState.unrecognized("x"))
        XCTAssertEqual(Set([CoverageState.unrecognized("x"), CoverageState(rawValue: "x")]).count, 1)
        XCTAssertTrue(CoverageState.unrecognized("x").isUnrecognized)
        XCTAssertFalse(CoverageState.unknown.isUnrecognized, "the service's own 'cannot tell' is a known value")
        XCTAssertEqual(DelegateReason.allCases, DelegateReason.known, "allCases lists only the known ones")
        XCTAssertFalse(DelegateReason.allCases.contains { $0.isUnrecognized })
    }

    /// The wire names the app knows equal the schema's enum, for the advisory enums the schema lists.
    func testAdvisoryEnumsKnowExactlyTheSchemaValues() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let schema = try JSONSerialization.jsonObject(
            with: Data(contentsOf: root.appendingPathComponent("api/schema.json"))) as! [String: Any]
        let defs = schema["$defs"] as! [String: Any]
        func wire(_ name: String) -> Set<String> { Set(((defs[name] as! [String: Any])["enum"] as! [String])) }
        XCTAssertEqual(Set(AttentionKind.known.map(\.rawValue)), wire("AttentionKind"))
        XCTAssertEqual(Set(DelegateReason.known.map(\.rawValue)), wire("DelegateReason"))
        XCTAssertEqual(Set(PendingReason.known.map(\.rawValue)), wire("PendingReason"))
    }

    // MARK: Safety-bearing: an unknown value fails the read

    private func assertStrict<E: Decodable>(_ type: E.Type, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertThrowsError(try decodeOne(E.self, "from_the_future"), "\(E.self) must stay strict", file: file, line: line)
    }

    func testSafetyBearingEnumsRefuseAnUnknownValue() {
        // What may be removed, why not, and what happened to it.
        assertStrict(CleanupGroup.self)
        assertStrict(CleanupReason.self)
        assertStrict(Protection.self)
        assertStrict(RemovalBlocker.self)
        assertStrict(RemovalStatus.self)
        assertStrict(RemovalReason.self)
        // What a worktree is and whether it can be read right now.
        assertStrict(Presence.self)
        assertStrict(ChangeState.self)
        assertStrict(MergeState.self)
        assertStrict(ActivityState.self)
        assertStrict(WorktreeKind.self)
        // What a repository is and what the app may do with it.
        assertStrict(Management.self)
        assertStrict(Availability.self)
        assertStrict(BackendKind.self)
        // Settings and the event plumbing the app subscribes with.
        assertStrict(LowSpaceMode.self)
        assertStrict(SettingsScope.self)
        assertStrict(EventTopic.self)
        assertStrict(ChangeKind.self)
        assertStrict(WorktreeField.self)
    }

    /// A new enum in `Models.swift` is strict until someone decides otherwise. Adding a conformance to
    /// `AdvisoryWireEnum` needs an ADR-1 decision, so the list is checked here.
    func testOnlyTheDecidedEnumsAreAdvisory() throws {
        let models = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Sources/Client/Models.swift")
        let text = try String(contentsOf: models, encoding: .utf8)
        let names = text.split(separator: "\n").compactMap { line -> String? in
            guard line.hasPrefix("public enum "), line.contains(": AdvisoryWireEnum") else { return nil }
            return line.dropFirst("public enum ".count).split(separator: ":").first.map(String.init)
        }
        XCTAssertEqual(Set(names), ["AttentionKind", "DelegateReason", "PendingReason", "CoverageState", "RegistryState", "ResyncReason"])
    }
}
