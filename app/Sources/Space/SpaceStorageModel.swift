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

    /// `measuring` is true while the table is still asking the service for sizes it has not measured yet (#260).
    public func update(_ list: [Worktree], measuring: Bool = false) {
        self.list = list
        byId = Dictionary(list.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        self.measuring = measuring
        store.listed(list)
    }

    public func seed(_ list: [Worktree], measuring: Bool = false) { update(list, measuring: measuring) }

    /// Everything the Space screen says about one worktree, worded only when it is asked for.
    public func section(_ id: String) -> SpacePresentation.Section? {
        guard let worktree = byId[id] else { return nil }
        let title = worktree.branch ?? URL(fileURLWithPath: worktree.path).lastPathComponent
        return SpacePresentation.section(
            worktree, title: title, store.scans[id] ?? .notScanned, count: list.count, .shipped, measuring)
    }

    public var canStop: Bool { store.scans.values.contains(.scanning) }
    public var canScanAll: Bool { !canStop && list.contains { $0.presence == .present } }

    /// How far the scans got, beside the buttons: the rows themselves do not say.
    public var status: String {
        if canStop { return "Scanning ignored folders…" }
        let done = list.filter { worktree in
            if case .done? = store.scans[worktree.id] { true } else { false }
        }.count
        return done == 0 ? "Ignored folders not scanned" : "Ignored folders scanned in \(done) of \(list.count) worktrees"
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
