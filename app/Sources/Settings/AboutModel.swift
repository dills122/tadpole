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

/// The About sheet: open and close, its links, and Finish Updating while an update waits. It also lists the links of
/// Settings' Help and information, so every address the app opens is in one model. Nothing happens before a button is
/// pressed. The update controls are in `UpdatesModel` (Settings), since 2026-12-11.
@MainActor
@Observable
public final class AboutModel {
    public private(set) var isOpen = false

    @ObservationIgnored private let readInfo: @MainActor () -> AboutInfo
    @ObservationIgnored private let links: AboutLinkSet
    @ObservationIgnored private let opener: LinkOpening
    /// Set by the owner of the window once it exists (it needs the model that holds this one).
    @ObservationIgnored public var onFinishUpdating: @MainActor () -> Void

    public init(
        info: @escaping @MainActor () -> AboutInfo, links: AboutLinkSet = .current, opener: LinkOpening = NoLinkOpener(),
        onFinishUpdating: @escaping @MainActor () -> Void = {}
    ) {
        self.readInfo = info
        self.links = links
        self.opener = opener
        self.onFinishUpdating = onFinishUpdating
    }

    /// The facts are cheap and read again each time, so a pending update shows as soon as it is known.
    public var presentation: AboutPresentation { AboutPresentation.make(info: readInfo(), links: links) }

    /// Settings' Help and information.
    public var helpInfo: HelpInfoPresentation { HelpInfoPresentation.make(links: links) }

    public func open() { isOpen = true }
    public func close() { isOpen = false }

    /// A link About or Help and information lists. An id neither lists opens nothing.
    public func openLink(id: String) {
        guard let link = (presentation.links + helpInfo.links).first(where: { $0.id == id }) else { return }
        opener.open(link.url)
    }

    /// Opens the system pane only. Changing the login item still requires a separate action.
    public func openLoginItemsSettings() {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension") else { return }
        opener.open(url)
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
