import Foundation
import XCTest
@testable import TadpoleClient

// Backlog item 0.3. Decodes the same golden files the Rust schema test validates
// (api/golden/*.json), re-encodes them, and requires the result to equal the file.
// A field the models do not know, or a value they cannot represent, fails the test.
// Item 3.1: the models are now the real ones from the TadpoleClient module.

// MARK: - Test

final class GoldenDecodingTests: XCTestCase {
    typealias RoundTrip = @Sendable (Data) throws -> Data

    static let decoder = TadpoleCoding.makeDecoder()
    static let encoder = TadpoleCoding.makeEncoder()

    static func rt<T: Codable & Sendable>(_ type: T.Type) -> RoundTrip {
        { data in try encoder.encode(try decoder.decode(T.self, from: data)) }
    }

    static func pair<P: Codable & Sendable, R: Codable & Sendable>(_ p: P.Type, _ r: R.Type) -> (request: RoundTrip, response: RoundTrip) {
        (rt(RPCRequest<P>.self), rt(RPCResponse<R>.self))
    }

    /// One typed decoder pair per method. Keys must equal x-methods in api/schema.json.
    static let methods: [String: (request: RoundTrip, response: RoundTrip)] = [
        "repos.list": pair(ReposListParams.self, ReposListResult.self),
        "repos.enroll": pair(EnrollParams.self, EnrollResult.self),
        "repos.pause": pair(RepoIdParams.self, RepoResult.self),
        "repos.resume": pair(RepoIdParams.self, ResumeResult.self),
        "repos.remove": pair(RepoIdParams.self, RepoRemoveResult.self),
        "worktrees.list": pair(WorktreesListParams.self, WorktreesListResult.self),
        "worktrees.inspect": pair(WorktreeIdParams.self, InspectResult.self),
        "worktrees.remove": pair(WorktreeRemoveParams.self, WorktreeRemoveResult.self),
        "worktrees.forceRemove": pair(ForceRemoveParams.self, ForceRemoveResult.self),
        "cleanup.candidates": pair(CandidatesParams.self, CandidatesResult.self),
        "cleanup.remove": pair(CleanupRemoveParams.self, CleanupRemoveResult.self),
        "settings.get": pair(SettingsGetParams.self, SettingsGetResult.self),
        "settings.set": pair(SettingsSetParams.self, SettingsView.self),
        "diagnostics.status": pair(NoParams.self, StatusResult.self),
        "events.subscribe": pair(SubscribeParams.self, SubscribeResult.self),
    ]

    static let notifications: [String: RoundTrip] = [
        "events.repoChanged": rt(RPCNotification<RepoChanged>.self),
        "events.worktreeChanged": rt(RPCNotification<WorktreeChanged>.self),
        "events.attentionChanged": rt(RPCNotification<AttentionChanged>.self),
        "events.settingsChanged": rt(RPCNotification<SettingsChanged>.self),
        "events.resync": rt(RPCNotification<Resync>.self),
    ]

    var root: URL {
        // app/Tests/TadpoleAPITests/<this file> -> repository root
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return url
    }
    var goldenDir: URL { root.appendingPathComponent("api/golden") }

    func json(_ url: URL) throws -> Any {
        try JSONSerialization.jsonObject(with: Data(contentsOf: url), options: [.fragmentsAllowed])
    }

    /// Drop nulls so an explicit `null` equals an omitted optional.
    func stripNulls(_ value: Any) -> Any {
        if let dict = value as? [String: Any] {
            return dict.filter { !($0.value is NSNull) }.mapValues(stripNulls)
        }
        if let array = value as? [Any] { return array.map(stripNulls) }
        return value
    }

    /// `<method>.request|response|notification.json` or `<method>.error.<kind>.json`.
    func parse(_ file: String) -> (method: String, kind: String)? {
        guard file.hasSuffix(".json") else { return nil }
        let stem = String(file.dropLast(5))
        for kind in ["request", "response", "notification"] where stem.hasSuffix("." + kind) {
            return (String(stem.dropLast(kind.count + 1)), kind)
        }
        if let range = stem.range(of: ".error.") { return (String(stem[..<range.lowerBound]), "error") }
        // Variants: `<method>.request.<variant>.json` and `<method>.response.<variant>.json`.
        for kind in ["request", "response"] {
            if let range = stem.range(of: "." + kind + ".", options: .backwards) {
                return (String(stem[..<range.lowerBound]), kind)
            }
        }
        return nil
    }

    func testSchemaMethodsMatchTheTypedDecoders() throws {
        let schema = try json(root.appendingPathComponent("api/schema.json")) as! [String: Any]
        XCTAssertEqual(schema["x-version"] as? String, "tadpole/0")
        XCTAssertEqual(Set((schema["x-methods"] as! [String: Any]).keys), Set(Self.methods.keys))
        XCTAssertEqual(Set((schema["x-notifications"] as! [String: Any]).keys), Set(Self.notifications.keys))
    }

    func testEveryGoldenFileDecodesAndRoundTrips() throws {
        let files = try FileManager.default.contentsOfDirectory(atPath: goldenDir.path).sorted()
        XCTAssertGreaterThanOrEqual(files.count, 66)
        var seen = 0
        for file in files {
            guard let (method, kind) = parse(file) else { return XCTFail("unexpected golden file \(file)") }
            let url = goldenDir.appendingPathComponent(file)
            let data = try Data(contentsOf: url)
            let roundTrip: RoundTrip
            switch kind {
            case "request": roundTrip = try XCTUnwrap(Self.methods[method]?.request, "no decoder for \(file)")
            case "response": roundTrip = try XCTUnwrap(Self.methods[method]?.response, "no decoder for \(file)")
            case "notification": roundTrip = try XCTUnwrap(Self.notifications[method], "no decoder for \(file)")
            default: roundTrip = Self.rt(ErrorResponse.self)
            }
            let again = try roundTrip(data)
            let want = stripNulls(try json(url)) as! NSDictionary
            let got = stripNulls(try JSONSerialization.jsonObject(with: again)) as! NSDictionary
            XCTAssertEqual(got, want, "\(file) did not survive decode and encode")
            seen += 1
        }
        XCTAssertEqual(seen, files.count)
    }

    func testNotImplementedIsADeclaredTransportErrorAndDecodes() throws {
        let schema = try json(root.appendingPathComponent("api/schema.json")) as! [String: Any]
        XCTAssertTrue((schema["x-transport-errors"] as! [String]).contains("not_implemented"))
        let codes = schema["x-errors"] as! [String: [String: Int]]
        XCTAssertEqual(codes["not_implemented"]?["code"], -32013)
        let data = try Data(contentsOf: goldenDir.appendingPathComponent("rpc.error.not_implemented.json"))
        let e = try Self.decoder.decode(ErrorResponse.self, from: data)
        XCTAssertEqual(e.error.data.kind, "not_implemented")
        XCTAssertEqual(e.error.code, -32013)
        XCTAssertEqual(e.error.message, "Method repos.list is not implemented yet.")
    }

    func testEveryMethodHasRequestResponseAndErrorGoldens() throws {
        let files = Set(try FileManager.default.contentsOfDirectory(atPath: goldenDir.path))
        for method in Self.methods.keys {
            XCTAssertTrue(files.contains("\(method).request.json"), method)
            XCTAssertTrue(files.contains("\(method).response.json"), method)
            XCTAssertTrue(files.contains { $0.hasPrefix("\(method).error.") }, "\(method) has no error golden")
        }
        for name in Self.notifications.keys {
            XCTAssertTrue(files.contains("\(name).notification.json"), name)
        }
    }

    // D3c: the typed Delegate reason and the unmeasurable slot.

    func testDelegateReasonRawValuesEqualTheSchemaEnum() throws {
        let schema = try json(root.appendingPathComponent("api/schema.json")) as! [String: Any]
        let defs = schema["$defs"] as! [String: Any]
        let wire = (defs["DelegateReason"] as! [String: Any])["enum"] as! [String]
        XCTAssertEqual(Set(DelegateReason.allCases.map(\.rawValue)), Set(wire))
        XCTAssertEqual(DelegateReason.allCases.count, wire.count)
    }

    func testInspectGoldenCarriesTheUnmeasurableSlot() throws {
        let data = try Data(contentsOf: goldenDir.appendingPathComponent("worktrees.inspect.response.json"))
        let r = try Self.decoder.decode(RPCResponse<InspectResult>.self, from: data).result
        XCTAssertEqual(r.worktree.space.unmeasurable.files, 3)
        XCTAssertEqual(r.worktree.space.unmeasurable.allocatedUpperBoundBytes, 12288)
    }

    func testStatusGoldenCarriesTypedDelegations() throws {
        let data = try Data(contentsOf: goldenDir.appendingPathComponent("diagnostics.status.response.json"))
        let r = try Self.decoder.decode(RPCResponse<StatusResult>.self, from: data).result
        let delegations = try XCTUnwrap(r.delegations, "the golden status reports its delegations")
        XCTAssertEqual(delegations.count, 3)
        XCTAssertEqual(delegations.first?.reason, .postCheckoutHook)
        XCTAssertEqual(delegations.first?.count, 3)
    }

    func settingsGet(_ name: String) throws -> RPCResponse<SettingsGetResult> {
        let data = try Data(contentsOf: goldenDir.appendingPathComponent(name))
        return try Self.decoder.decode(RPCResponse<SettingsGetResult>.self, from: data)
    }

    func testSettingsGetWithoutRepoIdHasNoOverride() throws {
        let request = try Self.decoder.decode(
            RPCRequest<SettingsGetParams>.self,
            from: Data(contentsOf: goldenDir.appendingPathComponent("settings.get.request.json")))
        XCTAssertNil(request.params.repoId)
        let r = try settingsGet("settings.get.response.json").result
        XCTAssertNil(r.repoId)
        XCTAssertEqual(r.resolved.inactivityDays.effective, 30)
        XCTAssertEqual(r.resolved.inactivityDays.appDefault, 30)
        XCTAssertNil(r.resolved.inactivityDays.repoOverride)
        XCTAssertNil(r.resolved.mergeTarget.repoOverride)
    }

    func testSettingsGetForRepoWithOverrideCarriesEffectiveDefaultAndOverride() throws {
        let request = try Self.decoder.decode(
            RPCRequest<SettingsGetParams>.self,
            from: Data(contentsOf: goldenDir.appendingPathComponent("settings.get.request.repo_override.json")))
        XCTAssertEqual(request.params.repoId, "repo_d4e5f6")
        let r = try settingsGet("settings.get.response.repo_override.json").result
        XCTAssertEqual(r.repoId, "repo_d4e5f6")
        XCTAssertEqual(r.resolved.inactivityDays.effective, 14)
        XCTAssertEqual(r.resolved.inactivityDays.appDefault, 30)
        XCTAssertEqual(r.resolved.inactivityDays.repoOverride, 14)
        XCTAssertEqual(r.resolved.mergeTarget.effective, "origin/develop")
        XCTAssertNil(r.resolved.mergeTarget.appDefault)
        XCTAssertEqual(r.resolved.mergeTarget.repoOverride, "origin/develop")
    }

    func testSettingsGetForRepoInheritingTheDefaultHasNullOverrides() throws {
        let r = try settingsGet("settings.get.response.repo_inherits.json").result
        XCTAssertEqual(r.repoId, "repo_a1b2c3")
        XCTAssertEqual(r.resolved.inactivityDays.effective, r.resolved.inactivityDays.appDefault)
        XCTAssertNil(r.resolved.inactivityDays.repoOverride)
        XCTAssertNil(r.resolved.mergeTarget.repoOverride)
        // The override must be an explicit null on the wire, not an omitted key.
        let doc = try json(goldenDir.appendingPathComponent("settings.get.response.repo_inherits.json")) as! [String: Any]
        let resolved = (doc["result"] as! [String: Any])["resolved"] as! [String: Any]
        for name in ["inactivity_days", "merge_target"] {
            let setting = resolved[name] as! [String: Any]
            XCTAssertTrue(setting["repo_override"] is NSNull, name)
        }
    }

    func testSettingsGetUnknownRepoIdIsTheTypedRepoNotFoundError() throws {
        let data = try Data(contentsOf: goldenDir.appendingPathComponent("settings.get.error.repo_not_found.json"))
        let e = try Self.decoder.decode(ErrorResponse.self, from: data)
        XCTAssertEqual(e.error.code, -32003)
        XCTAssertEqual(e.error.data.kind, "repo_not_found")
        XCTAssertEqual(e.error.data.details?.repoId, "repo_zzzzzz")
        XCTAssertEqual(e.error.data.details?.field, "repo_id")
        let request = try Self.decoder.decode(
            RPCRequest<SettingsGetParams>.self,
            from: Data(contentsOf: goldenDir.appendingPathComponent("settings.get.request.repo_not_found.json")))
        XCTAssertEqual(request.params.repoId, "repo_zzzzzz")
    }

    func testDecodingRejectsAnUnknownEnumValue() throws {
        let url = goldenDir.appendingPathComponent("repos.list.response.json")
        var doc = try json(url) as! [String: Any]
        var result = doc["result"] as! [String: Any]
        var repos = result["repos"] as! [[String: Any]]
        repos[0]["management"] = "sleeping"
        result["repos"] = repos
        doc["result"] = result
        let data = try JSONSerialization.data(withJSONObject: doc)
        XCTAssertThrowsError(try Self.methods["repos.list"]!.response(data))
    }
}
