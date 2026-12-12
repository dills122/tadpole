import Foundation

/// Work that waits on the system (a child process, a pipe read, a disk walk) runs on a thread of its own, never on a
/// thread of Swift's cooperative pool. That pool has about one thread per core; every waiting task takes one for as long
/// as it waits, so a few of them stop all other async work in the app (swift-audit B3, V).
public enum BlockingWork {
    /// Runs `work` on a global queue and returns its answer.
    public static func run<T: Sendable>(
        qos: DispatchQoS.QoSClass = .userInitiated, _ work: @escaping @Sendable () -> T
    ) async -> T {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: qos).async { continuation.resume(returning: work()) }
        }
    }

    /// The same for work that can throw.
    public static func runThrowing<T: Sendable>(
        qos: DispatchQoS.QoSClass = .userInitiated, _ work: @escaping @Sendable () throws -> T
    ) async throws -> T {
        try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: qos).async { continuation.resume(with: Result { try work() }) }
        }
    }
}
