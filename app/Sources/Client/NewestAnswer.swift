/// Tells the newest answer of a refreshing model from an older one, and from one that comes after `stop()`.
///
/// Every `refresh()` takes a ticket with `begin()` before it asks, and applies its answer only if
/// `accepts(ticket)` still holds afterwards. A later `begin()` makes every older ticket stale, and `stop()` makes all
/// of them stale until `resume()`. `WorktreesModel` and `CleanupModel` keep the same two pieces by hand (a generation
/// counter and an active flag); the models that had neither use this.
public struct NewestAnswer: Sendable {
    private var generation = 0
    public private(set) var isStopped = false

    public init() {}

    /// Starts a read. The ticket is the newest until another `begin()` or `stop()`.
    @discardableResult
    public mutating func begin() -> Int {
        generation += 1
        return generation
    }

    /// True while `ticket` is the newest read and the model has not been stopped.
    public func accepts(_ ticket: Int) -> Bool { !isStopped && ticket == generation }

    /// The model is closed: answers already on the way are dropped.
    public mutating func stop() {
        isStopped = true
        generation += 1
    }

    /// The model observes again after a stop.
    public mutating func resume() { isStopped = false }
}
