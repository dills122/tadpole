import SwiftUI

/// Which marked parts of the main window are on screen, for lifecycle tests: a test hosts the real window offscreen
/// with a probe in the environment and reads, turn by turn, what appeared and what went away (FIX-SECTION-SWAP).
/// Nothing in the app reads it and the app never sets one (the environment default is nil), so a mark costs nothing.
@MainActor
public final class ScreenPresenceProbe {
    /// The marks on screen now.
    public private(set) var present: Set<String> = []
    /// Every mark that has appeared at least once since the probe was made or `reset()`.
    public private(set) var everShown: Set<String> = []

    public init() {}

    /// Forgets what was ever shown; keeps what is on screen.
    public func reset() { everShown = present }

    func appeared(_ mark: String) {
        present.insert(mark)
        everShown.insert(mark)
    }

    func disappeared(_ mark: String) { present.remove(mark) }
}

private struct ScreenPresenceProbeKey: EnvironmentKey {
    static let defaultValue: ScreenPresenceProbe? = nil
}

extension EnvironmentValues {
    /// A test sets this to see which marked parts of the window are on screen.
    public var screenPresenceProbe: ScreenPresenceProbe? {
        get { self[ScreenPresenceProbeKey.self] }
        set { self[ScreenPresenceProbeKey.self] = newValue }
    }
}

private struct PresenceMark: ViewModifier {
    @Environment(\.screenPresenceProbe) private var probe
    let mark: String

    func body(content: Content) -> some View {
        content
            .onAppear { probe?.appeared(mark) }
            .onDisappear { probe?.disappeared(mark) }
    }
}

extension View {
    /// Tells the environment's `ScreenPresenceProbe`, if a test set one, when this view appears and goes away.
    public func presenceMark(_ mark: String) -> some View {
        modifier(PresenceMark(mark: mark))
    }
}
