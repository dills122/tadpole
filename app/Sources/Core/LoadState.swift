import Foundation

/// Why the last read of a screen failed: the words for the person, and the technical text behind a Details control.
public struct LoadFailure: Equatable, Sendable {
    public let words: String
    public let details: String?

    public init(words: String, details: String? = nil) {
        self.words = words
        self.details = details
    }
}

/// Where the data of a screen came from.
public enum LoadOrigin: Equatable, Sendable {
    /// Nothing has been read or painted yet.
    case none
    /// Painted from an earlier session's list before the service answered. Not the service's word yet.
    case cached
    /// The service answered.
    case live
}

/// What a screen draws for its body (ADR-2.3). Derived by one pure function, `LoadPhase.make`, so a new screen does
/// not decide again what "loading", "failed", "empty" and "stale" mean.
public enum LoadPhase: Equatable, Sendable {
    /// Nothing to show yet and nothing has failed: a read is on its way.
    case loading
    /// Nothing to show and the read failed. The screen offers Retry. A failure never counts as loaded.
    case failed(LoadFailure)
    /// Data in hand, and there is nothing in it.
    case empty
    /// Data in hand. `stale` says it may be out of date: from the cache, the last refresh failed, or the link is down.
    /// Data already on screen stays visible on a refresh failure.
    case content(stale: Bool)

    /// The one rule. `hasValue` is "there is data to show", from the service or from the cache; a failure alone is
    /// never data.
    public static func make(hasValue: Bool, isEmpty: Bool, failure: LoadFailure?, stale: Bool) -> LoadPhase {
        guard hasValue else { return failure.map { .failed($0) } ?? .loading }
        return isEmpty ? .empty : .content(stale: stale)
    }
}

/// One screen's data and how much to trust it (ADR-2.3): the value, where it came from, when it was last read, why the
/// last read failed, and whether the link to the service is down. Plain data with no timing in it; `ScreenFeed` owns
/// the tasks that change it.
public struct LoadState<Value: Sendable>: Sendable {
    /// The data in hand: the last good answer, or the cached list painted first. Nil until one of them exists.
    public private(set) var value: Value?
    public private(set) var origin: LoadOrigin = .none
    /// The time of the last read the service answered. A failed refresh keeps it.
    public private(set) var lastSuccess: Date?
    /// Set by a failed read, cleared by the next good one. The value stays.
    public private(set) var lastFailure: LoadFailure?
    /// The connection to the service is down now. Set by the window; a read does not touch it.
    public var linkIsDown = false

    public init() {}

    /// True when there is something to show. A failure never makes this true.
    public var hasValue: Bool { value != nil }

    /// The service answered.
    public mutating func succeeded(_ newValue: Value, at date: Date) {
        value = newValue
        origin = .live
        lastSuccess = date
        lastFailure = nil
    }

    /// First paint from an earlier list. Never over data the service has already answered; returns whether it applied.
    @discardableResult
    public mutating func seeded(_ cached: Value) -> Bool {
        guard value == nil else { return false }
        value = cached
        origin = .cached
        return true
    }

    /// A read failed. Data in hand, its origin and its time stay.
    public mutating func failed(_ failure: LoadFailure) {
        lastFailure = failure
    }

    /// The failure is forgotten without a new answer (a failure that is not worth showing, such as "service down").
    public mutating func clearFailure() {
        lastFailure = nil
    }

    /// The value is replaced without a read (a model that rebuilds it from its own state). Keeps origin and times.
    public mutating func replaceValue(_ newValue: Value) {
        value = newValue
    }

    /// May be out of date: from the cache, or the last refresh failed, or the link is down.
    public var isStale: Bool { origin == .cached || lastFailure != nil || linkIsDown }

    /// What the body shows. `isEmpty` says whether the value in hand holds nothing.
    public func phase(isEmpty: (Value) -> Bool) -> LoadPhase {
        LoadPhase.make(
            hasValue: value != nil, isEmpty: value.map(isEmpty) ?? true, failure: lastFailure, stale: isStale)
    }
}
