import Foundation
import Observation
import os
import TadpoleClient
import TadpoleCore

/// Which checkout is at a path: the file numbers and birth times of its folder and of its `.git`. The service gives a
/// checkout made again at the same path the same ids, and its events can be merged or lost, so only the disk can tell
/// (issue #974). `lstat` of those two only: no contents, no walk.
struct CheckoutStamp: Equatable, Sendable {
    struct Entry: Equatable, Sendable {
        let number: UInt64
        let bornSeconds, bornNanoseconds: Int

        init?(path: String) {
            var info = stat()
            guard lstat(path, &info) == 0 else { return nil }
            (number, bornSeconds, bornNanoseconds) = (info.st_ino, info.st_birthtimespec.tv_sec, info.st_birthtimespec.tv_nsec)
        }
    }
    private let folder, git: Entry

    /// Nil when either cannot be read: such a checkout is never taken to be the same one later.
    init?(path: String, lookUp: (String) -> Entry?) {
        guard let folder = lookUp(path), let git = lookUp(path + "/.git") else { return nil }
        (self.folder, self.git) = (folder, git)
    }

    /// The stamps of those paths that can be read. Never on the main actor: a volume that does not answer would stop
    /// the window (ADR-4). Once the calling task is cancelled no further lookup is made; one already running ends by
    /// itself. The answer of a cancelled read is partial and must not be used.
    static func read(
        _ paths: [String], lookUp: @escaping @Sendable (String) -> Entry? = { Entry(path: $0) }
    ) async -> [String: CheckoutStamp] {
        // The read runs on a thread of its own, which task cancellation does not reach: the flag carries it there.
        let cancelled = OSAllocatedUnfairLock(initialState: false)
        return await withTaskCancellationHandler {
            await BlockingWork.run {
                let ask = { (path: String) -> Entry? in cancelled.withLock { $0 } ? nil : lookUp(path) }
                return Dictionary(
                    paths.compactMap { path in CheckoutStamp(path: path, lookUp: ask).map { (path, $0) } },
                    uniquingKeysWith: { first, _ in first })
            }
        } onCancel: {
            cancelled.withLock { $0 = true }
        }
    }
}

/// A finished ignored-folder scan. Only this repository, worktree and checkout can reclaim it.
public struct KeptScan: Equatable, Sendable {
    let repoId: String
    let worktreeId: String
    let path: String
    let stamp: CheckoutStamp
    let result: IgnoredScan
}

/// In-memory scans for one repository. The caller supplies the existing list. This store has
/// no service connection, refresh timer, event stream or access to a table cache.
@MainActor
@Observable
public final class SpaceScanStore {
    public let repoId: String
    public private(set) var scans: [String: ScanState] = [:]
    @ObservationIgnored private let scanner: IgnoredScanner
    @ObservationIgnored private var paths: [String: String]?
    /// The caller has read its list since it made this store. Until then the list may be older than a kept scan
    /// (a seed, or one read before another screen did the scanning), so a kept scan it does not name stays pending.
    @ObservationIgnored private var hasFreshList = false
    @ObservationIgnored private var disposed = false
    /// The legacy screen caches its presentation, including the service's own size measurements.
    @ObservationIgnored var onChange: (() -> Void)?

    /// Reference identity distinguishes a newer walk of the very same checkout from a slow check.
    private final class WalkedCheckout {
        let path: String
        let stamp: CheckoutStamp?
        init(path: String, stamp: CheckoutStamp?) { (self.path, self.stamp) = (path, stamp) }
    }

    @ObservationIgnored private var walked: [String: WalkedCheckout] = [:]
    @ObservationIgnored private var unverified: [String: KeptScan] = [:]
    /// Visibility gates automatic verification and new requests. A walk the user already
    /// requested (including Scan All) keeps its two identity checks across hide, as in #986.
    @ObservationIgnored public var isOnScreen = false {
        didSet {
            guard isOnScreen != oldValue, !disposed else { return }
            if isOnScreen {
                checks.resume()
                if !walked.isEmpty || !unverified.isEmpty { scheduleCheck() }
            } else {
                cancelCheck()
            }
        }
    }

    /// Only the newest check is applied, and none begun before the screen was left.
    @ObservationIgnored private var checks = NewestAnswer()
    /// The disk read of the newest check, cancelled when its answer is no longer wanted.
    @ObservationIgnored private var reading: Task<[String: CheckoutStamp], Never>?
    /// How the disk is asked for checkout identities. Tests replace it to hold an answer, as a slow volume would.
    @ObservationIgnored var readStamps: @Sendable ([String]) async -> [String: CheckoutStamp] = {
        await CheckoutStamp.read($0)
    }
    /// The latest check of retained results, for tests to await.
    @ObservationIgnored private(set) var checking: Task<Void, Never>?
    @ObservationIgnored private var running: [String: RunningScan] = [:]
    @ObservationIgnored private var batches = NewestAnswer()
    @ObservationIgnored private var batch: Int?

    private struct RunningScan {
        let path: String
        let task: Task<Void, Never>
        var before: ScanState?
    }

    public init(repoId: String, scanner: IgnoredScanner = FileSystemIgnoredScanner()) {
        self.repoId = repoId
        self.scanner = scanner
    }

    /// A list from before. Explicit scans are offered on it too, and it alone never
    /// causes a disk read. A pending restore still needs a visible check of the actual checkout.
    func seed(_ list: [Worktree]) {
        guard !disposed else { return }
        apply(list, fresh: false)
        if isOnScreen, !unverified.isEmpty { scheduleCheck() }
    }

    public func update(_ list: [Worktree]) async {
        guard !disposed else { return }
        apply(list, fresh: true)
        await checkRetained()
    }

    /// The caller read its list again: it is applied at once and, on screen, what is kept is checked in the background.
    func listed(_ list: [Worktree]) {
        guard !disposed else { return }
        apply(list, fresh: true)
        if isOnScreen { scheduleCheck() }
    }

    private func apply(_ list: [Worktree], fresh: Bool) {
        checking?.cancel()
        let present = Dictionary(
            list.filter { $0.presence == .present }.map { ($0.id, $0.path) }, uniquingKeysWith: { first, _ in first })
        paths = present
        for (id, run) in running where present[id] != run.path { cancelWalk(id) }
        for (id, checkout) in walked where present[id] != checkout.path { drop(id) }
        if fresh {
            hasFreshList = true
            unverified = unverified.filter { present[$0.key] == $0.value.path }
        }
        onChange?()
    }

    private func drop(_ id: String) {
        walked[id] = nil
        if running[id] != nil { running[id]?.before = nil } else { scans[id] = nil }
    }

    private func cancelCheck() {
        checks.stop()
        reading?.cancel()
        reading = nil
        checking?.cancel()
    }

    @discardableResult
    private func scheduleCheck() -> Task<Void, Never> {
        checking?.cancel()
        let task = Task { [weak self] in
            guard !Task.isCancelled, let self else { return }
            await self.checkRetained()
        }
        checking = task
        return task
    }

    private func checkRetained() async {
        guard isOnScreen, !disposed, paths != nil else { return }
        let ticket = checks.begin()
        reading?.cancel()
        reading = nil
        // Only what the list names: a kept scan still waiting for a fresh list is not asked about.
        let waiting = unverified.filter { paths?[$0.key] == $0.value.path }
        let shown = walked
        let asked = Set(waiting.values.map(\.path) + shown.values.map(\.path))
        guard !asked.isEmpty else { return }
        let read = readStamps
        let task = Task { () -> [String: CheckoutStamp] in
            guard !Task.isCancelled else { return [:] }
            return await read(Array(asked))
        }
        reading = task
        let now = await task.value
        guard checks.accepts(ticket) else { return }
        reading = nil
        for (id, checkout) in shown where walked[id] === checkout {
            if now[checkout.path] != checkout.stamp { drop(id) }
        }
        for (id, scan) in waiting where unverified[id] == scan {
            unverified[id] = nil
            guard now[scan.path] == scan.stamp, scans[id] == nil else { continue }
            scans[id] = .done(scan.result)
            walked[id] = WalkedCheckout(path: scan.path, stamp: scan.stamp)
        }
        onChange?()
    }

    public func scan(worktreeId id: String) async {
        guard isOnScreen, !disposed, let path = paths?[id] else { return }
        await start(id, path: path)
    }

    /// Independent row requests may overlap, but never two walks of the same row.
    private func start(_ id: String, path: String) async {
        guard running[id] == nil else { return }
        unverified[id] = nil
        let task = Task { await walk(id, path: path) }
        running[id] = RunningScan(path: path, task: task, before: scans[id])
        scans[id] = .scanning
        onChange?()
        await task.value
    }

    private func walk(_ id: String, path: String) async {
        guard !Task.isCancelled else { return }
        let start = await readStamps([path])[path]
        guard !Task.isCancelled else { return }
        if walked[id]?.stamp != start { drop(id) }
        let result = await scanner.scan(worktreePath: path)
        guard !Task.isCancelled else { return }
        let end = await readStamps([path])[path]
        // Stop, discard and list changes cancel the task and own the cleanup in that case.
        guard !Task.isCancelled else { return }
        running[id] = nil
        drop(id)
        if start == end {
            // As before, a checkout unidentified at both ends may be shown here but is never kept.
            scans[id] = .done(result)
            walked[id] = WalkedCheckout(path: path, stamp: start)
        }
        onChange?()
    }

    /// Follow the caller's display order. A later list cannot redirect a queued walk to a different path.
    public func scanAll(worktreeIds: [String]) async {
        guard isOnScreen, !disposed, batch == nil, running.isEmpty, let original = paths else { return }
        batches.resume()
        let ticket = batches.begin()
        batch = ticket
        defer { if batches.accepts(ticket) { batch = nil } }
        for id in worktreeIds {
            guard batches.accepts(ticket) else { break }
            guard let path = original[id], paths?[id] == path else { continue }
            await start(id, path: path)
        }
    }

    public func stopScans() {
        batches.stop()
        batch = nil
        guard !running.isEmpty else { return }
        for id in running.keys { cancelWalk(id) }
        onChange?()
    }

    private func cancelWalk(_ id: String) {
        guard let run = running.removeValue(forKey: id) else { return }
        run.task.cancel()
        scans[id] = run.before
    }

    /// Keep a previous completed walk during a rescan. Pending results still require verification.
    public var finishedScans: [String: KeptScan] {
        var kept = unverified
        for (id, checkout) in walked {
            let state = running[id]?.before ?? scans[id]
            if case .done(let result) = state, let stamp = checkout.stamp {
                kept[id] = KeptScan(repoId: repoId, worktreeId: id, path: checkout.path, stamp: stamp, result: result)
            }
        }
        return kept
    }

    @discardableResult
    public func restore(_ kept: [String: KeptScan]) -> Task<Void, Never> {
        guard !disposed else { return Task {} }
        for (id, scan) in kept where scan.repoId == repoId && scan.worktreeId == id && scans[id] == nil {
            guard !hasFreshList || paths?[id] == scan.path else { continue }
            unverified[id] = scan
        }
        return scheduleCheck()
    }

    public func forgetScans() {
        cancelCheck()
        if isOnScreen { checks.resume() }
        stopScans()
        scans = [:]
        walked = [:]
        unverified = [:]
        paths = nil
        hasFreshList = false
        onChange?()
    }

    public func dispose() {
        isOnScreen = false
        disposed = true
        stopScans()
    }
}
