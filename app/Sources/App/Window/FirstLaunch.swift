import Foundation

/// Remembers that the first-launch decision was taken, so the window is never opened
/// automatically twice (owner decision 2026-12-08, docs/design/app-ui.md section 6 item 7).
public protocol FirstLaunchStore: Sendable {
    var hasDecided: Bool { get }
    func markDecided()
}

public struct UserDefaultsFirstLaunchStore: FirstLaunchStore {
    // Sendable: `UserDefaults` is documented as safe to use from any thread; this `let` is never reassigned.
    nonisolated(unsafe) private let defaults: UserDefaults
    private static let key = "tadpole.firstLaunchWindowDecided"

    public init(defaults: UserDefaults = .standard) { self.defaults = defaults }

    public var hasDecided: Bool { defaults.bool(forKey: Self.key) }
    public func markDecided() { defaults.set(true, forKey: Self.key) }
}
