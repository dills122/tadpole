import Foundation
import Observation
import os
import TadpoleSettings
import TadpoleWorktrees

/// A stand-in finish, driven by `UpdateFinishContract` (the real contract). It runs nothing; it records the choices it
/// was given. Moved out of `TadpoleSettings` (audit P9): the app never used it.
@MainActor
@Observable
public final class ScriptedUpdateFinishing: UpdateFinishing {
    public var phase: UpdateFinishPhase?
    public private(set) var performed: [UpdateFinishAction] = []

    public init(phase: UpdateFinishPhase? = nil) { self.phase = phase }

    /// Applies one line of the finish run's output (an event or the final report). A line it cannot read changes nothing.
    public func apply(line: String) {
        if let next = UpdateFinishContract.phase(after: phase, line: line) { phase = next }
    }

    public func perform(_ action: UpdateFinishAction) {
        performed.append(action)
        if action == .dismissDone, case .done = phase { phase = nil }
    }
}

/// Keeps the sort in memory only, so a test never touches the person's defaults. Moved out of `TadpoleWorktrees`
/// (audit P9): the app never used it.
public final class MemoryWorktreeSortStore: WorktreeSortStore {
    private let value: OSAllocatedUnfairLock<[WorktreeSort]?>
    public init(_ value: [WorktreeSort]? = nil) { self.value = OSAllocatedUnfairLock(initialState: value) }
    public func load() -> [WorktreeSort]? { value.withLock { $0 } }
    public func save(_ sorts: [WorktreeSort]) { value.withLock { $0 = sorts } }
}
