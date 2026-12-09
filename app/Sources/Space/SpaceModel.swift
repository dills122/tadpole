import Foundation
import Observation
import TadpoleClient
import TadpoleRepos

/// Where the model reads worktrees from. The live one wraps `DaemonClient`; tests use a fake.
public protocol SpaceSource: Sendable {
    func load(repoId: String) async throws -> [Worktree]
}

public struct DaemonSpaceSource: SpaceSource {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func load(repoId: String) async throws -> [Worktree] {
        try await client.worktreesList(repoId: repoId).worktrees
    }
}

/// The space screen of one repository. The service's numbers refresh on events; the
/// ignored-folder scan walks the disk, so it runs only when the person asks, one worktree
/// at a time.
@MainActor
@Observable
public final class SpaceModel {
    public let repoId: String
    public private(set) var presentation: SpacePresentation = .make(worktrees: [], scans: [:])
    public private(set) var hasLoaded = false
    /// Set when the last refresh failed. The previous list stays on screen.
    public private(set) var loadError: String?

    @ObservationIgnored private let source: SpaceSource
    @ObservationIgnored private let scanner: IgnoredScanner
    @ObservationIgnored private var worktrees: [Worktree] = []
    @ObservationIgnored private var scans: [String: ScanState] = [:]
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var coalescer: RefreshCoalescer?

    public init(repoId: String, source: SpaceSource, scanner: IgnoredScanner = FileSystemIgnoredScanner()) {
        self.repoId = repoId
        self.source = source
        self.scanner = scanner
    }

    /// The list on screen is the one from the last time (painted before the service answered, or the refresh failed).
    public private(set) var isFromLastTime = false

    /// The last list for the window to keep: only one the service has just answered. A list from the cache or
    /// from a failed refresh is not passed on again.
    public var worktreesSnapshot: [Worktree]? { hasLoaded && !isFromLastTime ? worktrees : nil }

    /// First paint from an earlier list; `refresh()` then replaces it. Marked as from the last time.
    public func seed(_ list: [Worktree]) {
        guard !hasLoaded else { return }  // never over a list the service has already answered
        worktrees = list
        hasLoaded = true
        isFromLastTime = true
        rebuild()
    }

    public func refresh() async {
        do {
            worktrees = try await source.load(repoId: repoId)
            // A worktree that is gone takes its scan with it.
            let live = Set(worktrees.map(\.id))
            scans = scans.filter { live.contains($0.key) }
            hasLoaded = true
            isFromLastTime = false
            loadError = nil
            rebuild()
        } catch {
            loadError = RepoActionWording.failure(error)
        }
    }

    /// Scans one worktree's ignored folders. Ignored when the worktree is unknown, is not
    /// plainly present, or already has a scan running.
    public func scan(worktreeId: String) async {
        guard let w = worktrees.first(where: { $0.id == worktreeId }), w.presence == .present,
              scans[worktreeId] != .scanning else { return }
        scans[worktreeId] = .scanning
        rebuild()
        let result = await scanner.scan(worktreePath: w.path)
        // The list may have been refreshed while the walk ran; only keep it for a worktree still there.
        guard worktrees.contains(where: { $0.id == worktreeId }) else { return }
        scans[worktreeId] = .done(result)
        rebuild()
    }

    /// Scans every worktree that can be scanned, one after the other. The walk reads the disk and
    /// changes nothing, so it is bounded to one at a time.
    public func scanAll() async {
        for section in presentation.sections where section.canScan {
            await scan(worktreeId: section.id)
        }
    }

    private func rebuild() {
        presentation = SpacePresentation.make(worktrees: worktrees, scans: scans)
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list. Notifications are hints, so each one triggers a refetch.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        task?.cancel()
        coalescer?.cancel()
        let repoId = self.repoId
        let coalescer = RefreshCoalescer { [weak self] in await self?.refresh() }
        self.coalescer = coalescer
        task = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                switch event {
                case .connected, .notification(.resync):
                    coalescer.request()
                case .notification(.repoChanged(let c)) where c.repoId == repoId:
                    coalescer.request()
                case .notification(.worktreeChanged(let c)) where c.repoId == repoId:
                    coalescer.request()
                default:
                    break
                }
            }
        }
    }

    public func stop() {
        task?.cancel()
        task = nil
        coalescer?.cancel()
        coalescer = nil
    }
}
