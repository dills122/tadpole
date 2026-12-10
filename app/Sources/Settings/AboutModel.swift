import Foundation
import Observation
import TadpoleUI

/// Opens an address in the person's browser. The real one is `NSWorkspace` (built in one place, `AboutLive`); tests
/// use a fake. Tadpole itself makes no network call: the browser does the loading.
public protocol LinkOpening: Sendable {
    func open(_ url: URL)
}

/// Where nothing real is wired (tests, previews): opens nothing.
public struct NoLinkOpener: LinkOpening {
    public init() {}
    public func open(_ url: URL) {}
}

/// The About sheet: open and close, and the three things its buttons do. Nothing happens before a button is pressed.
@MainActor
@Observable
public final class AboutModel {
    public private(set) var isOpen = false

    @ObservationIgnored private let readInfo: @MainActor () -> AboutInfo
    @ObservationIgnored private let links: AboutLinkSet
    @ObservationIgnored private let opener: LinkOpening
    @ObservationIgnored private let updater: UpdateChecking
    /// Mirrors the update client's daily-check choice so the switch redraws when it is pressed.
    public private(set) var dailyCheckOn: Bool
    /// Set by the owner of the window once it exists (it needs the model that holds this one).
    @ObservationIgnored public var onFinishUpdating: @MainActor () -> Void

    public init(
        info: @escaping @MainActor () -> AboutInfo, links: AboutLinkSet = .current, opener: LinkOpening = NoLinkOpener(),
        updater: UpdateChecking = NoUpdateChecker(), onFinishUpdating: @escaping @MainActor () -> Void = {}
    ) {
        self.updater = updater
        self.dailyCheckOn = updater.isAvailable && updater.dailyCheckEnabled
        self.readInfo = info
        self.links = links
        self.opener = opener
        self.onFinishUpdating = onFinishUpdating
    }

    /// Read again each time, so a pending update shows as soon as it is known.
    public var presentation: AboutPresentation {
        AboutPresentation.make(
            info: readInfo(), links: links, updates: UpdateState(isAvailable: updater.isAvailable, dailyCheckOn: dailyCheckOn))
    }

    public func open() { isOpen = true }
    public func close() { isOpen = false }

    /// "Check now": the update client asks the update address once. A copy that cannot update itself (not packaged, no update
    /// key) opens the Releases page in the browser instead. Nothing happens until this is called.
    public func checkNow() {
        if updater.isAvailable { updater.checkNow() } else { opener.open(AboutLinks.releasesURL) }
    }

    /// The "once a day" switch. Off until the person turns it on; ignored when the app cannot update itself.
    public func setDailyCheck(_ on: Bool) {
        guard updater.isAvailable else { return }
        updater.setDailyCheck(on)
        dailyCheckOn = updater.dailyCheckEnabled
    }

    /// A link the page lists. An id the page does not list opens nothing.
    public func openLink(id: String) {
        guard let link = presentation.links.first(where: { $0.id == id }) else { return }
        opener.open(link.url)
    }

    /// "Finish Updating…": the app's own guide for finishing the update.
    public func finishUpdating() { onFinishUpdating() }

    public var spec: SheetSpec {
        SheetSpec(title: AboutStrings.title.text, buttons: [
            SheetButtonSpec("close", AboutStrings.buttonClose.text, .cancel),
        ])
    }

    public func perform(_ id: String) {
        if id == "close" { close() }
    }
}
