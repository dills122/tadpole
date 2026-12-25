import Foundation
import Observation
import TadpoleClient

/// The scans behind the Worktrees table's storage detail (#1002). The caller hands it the list it already has: this
/// model reads no service, hears no events and walks a folder only when the person asks. Retention and identity checks
/// are `SpaceScanStore`'s, the same as the Space screen's (#974, #986).
@MainActor
@Observable
public final class SpaceStorageModel {
    public let repoId: String
    @ObservationIgnored private let store: SpaceScanStore
    private var list: [Worktree] = []
    private var byId: [String: Worktree] = [:]
    private var measuring = false

    public init(repoId: String, scanner: IgnoredScanner = FileSystemIgnoredScanner()) {
        self.repoId = repoId
        self.store = SpaceScanStore(repoId: repoId, scanner: scanner)
    }

    /// The storage surface is on view. Nothing new starts and no kept result is checked while it is not; a walk the
    /// person started goes on.
    public var isOnScreen: Bool {
        get { store.isOnScreen }
        set { store.isOnScreen = newValue }
    }

    var readStamps: @Sendable ([String]) async -> [String: CheckoutStamp] {
        get { store.readStamps }
        set { store.readStamps = newValue }
    }
    var checking: Task<Void, Never>? { store.checking }

    /// A list the caller has just read. `measuring` is true while the table is still asking the service for sizes it
    /// has not measured yet (#260).
    public func update(_ list: [Worktree], measuring: Bool = false) {
        take(list, measuring: measuring)
        store.listed(list)
    }

    /// The list the caller already had when it made this model. It may be older than a kept scan, so a scan it does
    /// not name waits for the next `update`.
    public func seed(_ list: [Worktree], measuring: Bool = false) {
        take(list, measuring: measuring)
        store.seed(list)
    }

    private func take(_ list: [Worktree], measuring: Bool) {
        self.list = list
        byId = Dictionary(list.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        self.measuring = measuring
    }

    /// Everything the Space screen says about one worktree, worded only when it is asked for.
    public func section(_ id: String) -> SpacePresentation.Section? {
        guard let worktree = byId[id] else { return nil }
        // From the text alone: a file URL made here would ask the disk, on the main actor (ADR-4).
        let title = worktree.branch ?? (worktree.path as NSString).lastPathComponent
        return SpacePresentation.section(
            worktree, title: title, store.scans[id] ?? .notScanned, count: list.count, .shipped, measuring)
    }

    public var canStop: Bool { store.scans.values.contains(.scanning) }
    public var canScanAll: Bool { !canStop && list.contains { $0.presence == .present } }

    /// How far the scans got, beside the buttons: the rows themselves do not say.
    public var status: String {
        if canStop { return "Scanning ignored folders…" }
        var scanned = 0
        var failed = 0
        for worktree in list {
            switch store.scans[worktree.id] {
            case .done(let scan) where scan.unavailableReason == nil: scanned += 1
            case .done, .failed: failed += 1
            case .notScanned, .scanning, nil: break
            }
        }
        let of = "of \(list.count) worktrees"
        if failed == 0 { return scanned == 0 ? "Ignored folders not scanned" : "Ignored folders scanned in \(scanned) \(of)" }
        if scanned == 0 { return "Could not scan ignored folders in \(failed) \(of)" }
        return "Ignored folders scanned in \(scanned) \(of); could not scan \(failed)"
    }

    public func scan(worktreeId: String) async { await store.scan(worktreeId: worktreeId) }

    /// Largest first, the order the Space screen walks them in.
    public func scanAll() async {
        let sections = SpacePresentation.make(worktrees: list, scans: store.scans).sections
        await store.scanAll(worktreeIds: sections.filter(\.canScan).map(\.id))
    }

    public func stopScans() { store.stopScans() }
    public var finishedScans: [String: KeptScan] { store.finishedScans }

    @discardableResult
    public func restore(_ kept: [String: KeptScan]) -> Task<Void, Never> { store.restore(kept) }

    /// Also forgets the list: the repository is gone, and nothing is walked until another one is handed over.
    public func forgetScans() {
        list = []
        byId = [:]
        store.forgetScans()
    }

    public func dispose() { store.dispose() }
}
