import Foundation

/// The update client, as Settings' Updates section sees it (docs/design/updates.md). The real one is Sparkle, built in ONE place
/// (`SparkleUpdateChecker` in `TadpoleApp`); this protocol does not import it, so every screen and every test works against
/// a fake. Nothing here checks anything by itself: a check happens only when `checkNow()` is called (the person pressed
/// "Check now") or the person turned the daily check on.
@MainActor
public protocol UpdateChecking: AnyObject {
    /// False when this copy of the app cannot update itself (not packaged as Tadpole.app, or no usable update key).
    var isAvailable: Bool { get }
    /// The person's choice "Check for updates once a day". OFF until they turn it on.
    var dailyCheckEnabled: Bool { get }
    func setDailyCheck(_ on: Bool)
    /// "Check now": asks the update address once and shows the update client's own window.
    func checkNow()
    /// When the last check ran to an answer (Sparkle keeps it across launches). Nil when no check has run.
    var lastCheckDate: Date? { get }
}

public extension UpdateChecking {
    var lastCheckDate: Date? { nil }
}

/// Where nothing real is wired (tests that do not care, previews, an unpackaged build): cannot update, does nothing.
@MainActor
public final class NoUpdateChecker: UpdateChecking {
    public init() {}
    public var isAvailable: Bool { false }
    public var dailyCheckEnabled: Bool { false }
    public func setDailyCheck(_ on: Bool) {}
    public func checkNow() {}
}

/// The few calls the update client makes on Sparkle's updater (`SPUUpdater` conforms as it is). Kept here, without Sparkle,
/// so the opt-in rule in `UpdateClient` is tested with a fake (#549 F6).
@MainActor
public protocol UpdaterEngine: AnyObject {
    var automaticallyChecksForUpdates: Bool { get set }
    /// Sparkle's own record of the last check (`SPUUpdater.lastUpdateCheckDate`).
    var lastUpdateCheckDate: Date? { get }
    func start() throws
    func checkForUpdates()
}

public extension UpdaterEngine {
    var lastUpdateCheckDate: Date? { nil }
}

/// The update client's opt-in rule (tenet 10, owner decision 2026-12-09): building it asks nothing and turns nothing on. It
/// starts the engine only when the person presses Check now, turns the daily check on, or had turned it on in an earlier
/// run (the schedule needs a running client). It checks only on Check now. `UpdateClientTests` fails on any change to that.
@MainActor
public final class UpdateClient: UpdateChecking {
    private let engine: UpdaterEngine
    /// Objects the engine needs alive (Sparkle keeps its delegate and user driver weakly).
    private let keepAlive: [AnyObject]
    private var started = false

    public init(engine: UpdaterEngine, keepAlive: [AnyObject] = []) {
        self.engine = engine
        self.keepAlive = keepAlive
        if engine.automaticallyChecksForUpdates { _ = start() }
    }

    public var isAvailable: Bool { true }
    public var dailyCheckEnabled: Bool { engine.automaticallyChecksForUpdates }
    public var lastCheckDate: Date? { engine.lastUpdateCheckDate }

    public func setDailyCheck(_ on: Bool) {
        engine.automaticallyChecksForUpdates = on
        if on { _ = start() }
    }

    public func checkNow() {
        guard start() else { return }
        engine.checkForUpdates()
    }

    private func start() -> Bool {
        guard !started else { return true }
        do {
            try engine.start()
            started = true
        } catch {
            started = false
        }
        return started
    }
}

/// What the Updates section shows of the update client.
public struct UpdateState: Equatable, Sendable {
    public let isAvailable: Bool
    public let dailyCheckOn: Bool
    public init(isAvailable: Bool, dailyCheckOn: Bool) {
        self.isAvailable = isAvailable
        self.dailyCheckOn = dailyCheckOn
    }
    public static let unavailable = UpdateState(isAvailable: false, dailyCheckOn: false)
}

/// Decides, from the app's own `Info.plist`, whether the update client may be started at all. Pure.
///
/// The client is used only for a packaged app (`.app`) whose plist names an https update address and carries a real update
/// key. `scripts/make-app-bundle.sh` writes a clearly marked PLACEHOLDER key until the owner has run
/// `scripts/sparkle-keygen.sh`; a build with the placeholder must not start the client (it would show an alert on its own).
public enum UpdateConfiguration {
    public static func isUsable(info: [String: Any]?, isPackagedApp: Bool) -> Bool {
        guard isPackagedApp, let info else { return false }
        guard let feed = info["SUFeedURL"] as? String, feed.hasPrefix("https://"), URL(string: feed) != nil else { return false }
        guard let key = info["SUPublicEDKey"] as? String else { return false }
        return isRealPublicKey(key)
    }

    /// An EdDSA public key is 32 bytes written in base64.
    public static func isRealPublicKey(_ text: String) -> Bool {
        Data(base64Encoded: text)?.count == 32
    }
}
