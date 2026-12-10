import Foundation
import Observation
import TadpoleClient
import TadpoleRepos

/// The worktree list of one repository. Notifications are hints, so every relevant one
/// triggers a refetch.
@MainActor
@Observable
public final class WorktreesModel {
    public let repoId: String
    public private(set) var presentation: WorktreesPresentation = .empty
    /// What the window's table shows and what the person has done to it.
    public let table: WorktreeTableState
    public private(set) var hasLoaded = false
    /// Set when the last refresh failed. The previous list stays on screen.
    public private(set) var loadError: String?
    /// Technical text behind `loadError`, shown only behind a Details control.
    public private(set) var loadErrorDetails: String?
    /// The time the Last active cells are worded at; moved on each minute while the model observes (issue #526 F7).
    public let clock: MinuteClock

    @ObservationIgnored private let source: WorktreesSource
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var coalescer: RefreshCoalescer?
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private let pollInterval: Duration
    @ObservationIgnored private let maxPolls: Int
    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    typealias PollSleeper = @MainActor (Duration) async -> Void
    @ObservationIgnored var pollSleeper: PollSleeper = { try? await Task.sleep(for: $0) }
    @ObservationIgnored private var polls = 0
    /// Some worktree has no size yet and the service has not said it cannot measure it. Decided from the
    /// service's numbers, not from what the table shows, so giving up does not undo itself.
    @ObservationIgnored private var anyAwaitingSize = false

    /// `pollInterval` and `maxPolls` bound how long the model keeps asking for space that the
    /// daemon's one-second first look has not measured yet (issue #260); a change event ends the
    /// wait sooner, because every event refreshes.
    public init(
        repoId: String, source: WorktreesSource, sortStore: WorktreeSortStore = UserDefaultsWorktreeSortStore(),
        pollInterval: Duration = .seconds(3), maxPolls: Int = 10, clock: MinuteClock = MinuteClock()
    ) {
        self.clock = clock
        self.repoId = repoId
        self.source = source
        self.table = WorktreeTableState(store: sortStore)
        self.pollInterval = pollInterval
        self.maxPolls = maxPolls
    }

    public func refresh() async {
        do {
            let worktrees = try await source.load(repoId: repoId)
            anyAwaitingSize = worktrees.contains { WorktreesPresentation.isUnmeasured($0.space) && $0.space.unmeasurable.files == 0 }
            presentation = WorktreesPresentation.make(worktrees: worktrees)
            table.setRows(worktrees.map { WorktreeTableRow.make($0, measuringGivenUp: polls >= maxPolls) })
            hasLoaded = true
            loadError = nil
            loadErrorDetails = nil
            scheduleMeasuringPoll()
        } catch {
            loadError = RepoActionWording.failure(error)
            loadErrorDetails = RepoActionWording.developerDetails(error)
        }
    }

    /// While a worktree still says "Measuring…", asks again after a short wait, a bounded number of
    /// times, so the numbers appear without the person doing anything and a daemon that never
    /// measures is not asked forever.
    private func scheduleMeasuringPoll() {
        pollTask?.cancel()
        guard anyAwaitingSize else { polls = 0; return }
        guard polls < maxPolls else { return }
        polls += 1
        let wait = pollInterval
        let sleeper = pollSleeper
        pollTask = Task { [weak self] in
            await sleeper(wait)
            guard !Task.isCancelled else { return }
            await self?.refresh()
        }
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        task?.cancel()
        coalescer?.cancel()
        clock.start()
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
        pollTask?.cancel()
        pollTask = nil
        clock.stop()
    }
}
