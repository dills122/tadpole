import Foundation
import Observation
import TadpoleClient

/// The scans behind the Worktrees table's storage detail (#1002). The caller hands it the list it already has: this
/// model reads no service, hears no events and walks a folder only when the person asks.
@MainActor
@Observable
public final class SpaceStorageModel {
    public let repoId: String

    public init(repoId: String, scanner: IgnoredScanner = FileSystemIgnoredScanner()) {
        self.repoId = repoId
    }

    public var isOnScreen = false
    var readStamps: @Sendable ([String]) async -> [String: CheckoutStamp] = { _ in [:] }
    var checking: Task<Void, Never>? { nil }

    public func update(_ list: [Worktree], measuring: Bool = false) {}
    public func section(_ id: String) -> SpacePresentation.Section? { nil }
    public var canScanAll: Bool { false }
    public var canStop: Bool { false }
    public var status: String { "" }
    public func scan(worktreeId: String) async {}
    public func scanAll() async {}
    public func stopScans() {}
    public var finishedScans: [String: KeptScan] { [:] }
    @discardableResult
    public func restore(_ kept: [String: KeptScan]) -> Task<Void, Never> { Task {} }
    public func forgetScans() {}
    public func dispose() {}
}
