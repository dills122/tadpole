import Foundation

/// The update client, as the About sheet sees it (docs/design/updates.md). The real one is Sparkle, built in ONE place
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

/// What About shows of the update client.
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
