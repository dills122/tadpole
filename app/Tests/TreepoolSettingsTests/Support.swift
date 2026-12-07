import Foundation
import TreepoolClient
@testable import TreepoolSettings

func goldenURL(_ name: String, from file: String = #filePath) -> URL {
    var root = URL(fileURLWithPath: file)
    for _ in 0..<4 { root.deleteLastPathComponent() }
    return root.appendingPathComponent("api/golden/\(name)")
}

/// The golden JSON for `method`, optionally edited, decoded with the real client models.
func golden<R: Codable & Sendable>(_ method: String, edit: (inout [String: Any]) -> Void = { _ in }) throws -> R {
    let data = try Data(contentsOf: goldenURL("\(method).response.json"))
    var root = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = root["result"] as! [String: Any]
    edit(&result)
    root["result"] = result
    return try TreepoolCoding.makeDecoder().decode(
        RPCResponse<R>.self, from: JSONSerialization.data(withJSONObject: root)).result
}

struct FixedShim: ShimProbe {
    var state: ShimState
    func check() -> ShimState { state }
}

let shimOK = FixedShim(state: .first(dir: "/opt/tadpole/bin"))

final class FakePerformer: SettingsPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [String] = []
    private var _patches: [AppSettingsPatch] = []
    var calls: [String] { lock.withLock { _calls } }
    var patches: [AppSettingsPatch] { lock.withLock { _patches } }
    var settingsResult: Result<SettingsGetResult, Error>
    var statusResult: Result<StatusResult, Error>
    var reposResult: Result<[Repo], Error>
    /// What `settings.set` answers. Nil: the golden settings.set response.
    var setResult: Result<SettingsView, Error>

    init(
        settings: Result<SettingsGetResult, Error>? = nil, status: Result<StatusResult, Error>? = nil,
        repos: Result<[Repo], Error>? = nil, set: Result<SettingsView, Error>? = nil
    ) throws {
        settingsResult = try settings ?? .success(golden("settings.get"))
        statusResult = try status ?? .success(golden("diagnostics.status"))
        reposResult = try repos ?? .success((golden("repos.list") as ReposListResult).repos)
        setResult = try set ?? .success(golden("settings.set"))
    }

    func settings() async throws -> SettingsGetResult {
        lock.withLock { _calls.append("settings.get") }
        return try settingsResult.get()
    }
    func status() async throws -> StatusResult {
        lock.withLock { _calls.append("diagnostics.status") }
        return try statusResult.get()
    }
    func repos() async throws -> [Repo] {
        lock.withLock { _calls.append("repos.list") }
        return try reposResult.get()
    }
    func set(_ app: AppSettingsPatch) async throws -> SettingsView {
        lock.withLock { _calls.append("settings.set"); _patches.append(app) }
        return try setResult.get()
    }
}
