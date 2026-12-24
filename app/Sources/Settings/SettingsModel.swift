import Foundation
import Observation
import TadpoleClient
import TadpoleCore
import TadpoleUI

/// `settings.get`, `settings.set` and `repos.list`. The live one wraps `DaemonClient`; tests use a fake. The status is
/// not here: it has one owner, `StatusStore` (ADR-5.1), and this page reads it from there.
public protocol SettingsPerformer: Sendable {
    func settings() async throws -> SettingsGetResult
    func repos() async throws -> [Repo]
    func set(_ app: AppSettingsPatch) async throws -> SettingsView
}

public struct DaemonSettingsPerformer: SettingsPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func settings() async throws -> SettingsGetResult { try await client.settingsGet() }
    public func repos() async throws -> [Repo] { try await client.reposList().repos }
    public func set(_ app: AppSettingsPatch) async throws -> SettingsView {
        try await client.settingsSet(SettingsSetParams(app: app))
    }
}

/// Which control of the form a change belongs to.
public enum SettingsField: Equatable, Sendable {
    case inactivityDays
    case lowSpaceMode
    case minimum(volumeId: String)
    case startAtLogin
}

/// The settings and attention screen. The service owns every value and every rule; this
/// model asks, validates only what a person can mistype, sends one change at a time and
/// shows what the service answered.
@MainActor
@Observable
public final class SettingsModel: SectionHost {
    /// What the page shows. Built from what the page read and from the status store, so a new status redraws it without
    /// a read of the settings (ADR-5.1). `.empty` until the first read has finished.
    public var presentation: SettingsPresentation {
        guard hasLoaded else { return .empty }
        let revision = status.revision
        if let memo = presentationMemo, memo.inputs == inputsVersion, memo.status == revision { return memo.value }
        let made = SettingsPresentation.make(
            app: app, overrides: overrides, status: status.lastKnown, repos: feed.state.value, shim: shim, serviceDown: serviceDown,
            login: login.state())
        presentationMemo = (inputsVersion, revision, made)
        return made
    }
    /// The repository list the page read, how far to trust it, and the tasks that keep it fresh (ADR-2, ADR-3). The
    /// status is not part of it: the page reads the one status store (ADR-5.1).
    @ObservationIgnored let feed = ScreenFeed<[Repo]>()
    /// A read has finished, **also after a failed one**: the form draws from `hasLoaded` and `loadError` together
    /// (`SettingsView`). This is not `feed.state.hasValue`, which a failure never sets (ADR-2.3). Making the two agree
    /// changes what the page draws after a failed first load, so it waits for the held visible batch (B4).
    public private(set) var hasLoaded = false
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last load failed for a reason other than the service being down.
    public var loadError: String? { feed.state.lastFailure?.words }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public var loadErrorDetails: String? { feed.state.lastFailure?.details }
    /// Set when the last change was refused or failed. The shown values stay the service's.
    public private(set) var changeError: String?
    public private(set) var isSaving = false
    /// The control whose change the service last accepted, for a "Saved" mark beside it. Cleared by the next change.
    public private(set) var saved: SettingsField?
    /// Set when the login item could not be changed; the toggle shows what is true now.
    public private(set) var loginError: String?
    /// Which folded sections are open (owner decision 2026-12-15): all folded each time the page is opened, except one
    /// that needs a look, which opens itself.
    public private(set) var folds = SettingsFolds()

    /// Open now: opened by the person, or needing a look and not folded by them since the page opened.
    public func isOpen(_ section: SettingsSection) -> Bool {
        folds.isOpen(section, needsLook: presentation.needsLook(section))
    }

    public func setOpen(_ section: SettingsSection, _ open: Bool) { folds.set(section, open: open) }

    /// The page was opened from another screen: every section folded again.
    public func foldSections() { folds.reset() }

    @ObservationIgnored private let performer: SettingsPerformer
    @ObservationIgnored private let status: StatusStore
    /// Which inputs and which status the last `presentation` was made from, so a redraw does not make it again.
    @ObservationIgnored private var presentationMemo: (inputs: Int, status: Int, value: SettingsPresentation)?
    /// Counts the changes of what the page was read from, so a view that shows `presentation` redraws (observed).
    private var inputsVersion = 0
    @ObservationIgnored private let shimProbe: ShimProbe
    @ObservationIgnored private let login: LoginItemControl
    @ObservationIgnored private var app: AppSettings?
    @ObservationIgnored private var overrides: [RepoOverride] = []
    @ObservationIgnored private var serviceDown = false
    /// Counts the saves the service has accepted. A refresh whose settings were read before a save landed must not put
    /// them back, or the next edit would send the whole low-space value built from them and erase the save (issue #721).
    @ObservationIgnored private var savesAccepted = 0
    /// A change the service may have made although its answer never came (#977).
    private struct UnansweredChange {
        let patch: AppSettingsPatch
        let field: SettingsField
        /// Reads started before the change was sent: none of them can speak for it.
        let readsBeforeSend: Int
    }
    @ObservationIgnored private var unanswered: UnansweredChange?
    @ObservationIgnored private var readsStarted = 0
    /// Which read the settings in `app` came from.
    @ObservationIgnored private var appRead = 0
    /// What a failed start-at-login change asked for, until the login item shows it.
    @ObservationIgnored private var loginWanted: Bool?
    /// The last shim check. It reads files (a whole copy of Git and of the shim), so it runs off the main actor once per
    /// refresh, and every rebuild uses this answer.
    @ObservationIgnored private var shim: ShimState = .notFound(firstGit: nil)

    public init(
        performer: SettingsPerformer, status: StatusStore, shim: ShimProbe = PathShimProbe(),
        login: LoginItemControl = UnavailableLoginItem()
    ) {
        self.performer = performer
        self.status = status
        self.shimProbe = shim
        self.login = login
    }

    /// How a burst of events is waited out. Tests replace it, so that no clock is involved.
    var refreshSleeper: RefreshCoalescer.Sleeper {
        get { feed.coalesceSleeper }
        set { feed.coalesceSleeper = newValue }
    }

    /// Reads again (after `refreshNow`'s first read) whenever the service connects, says its attention, settings or
    /// repositories changed, or asks for a resync. Events are hints: a burst becomes one read and at most one more.
    /// Without this the page keeps "The Tadpole service is not running" after the service is back (audit item J, #722).
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        feed.observe(
            events, refreshNow: refreshNow,
            wants: { $0.affects(.settings) },
            refresh: { [weak self] in await self?.refresh() })
    }

    /// Ends the observation: no more reads from events.
    public func stop() { feed.endObservation() }

    /// The page is not on screen, or the window is hidden: no reads until `observe` is called again.
    public func pause() { feed.endObservation() }

    /// The model is discarded.
    public func dispose() { feed.endObservation() }

    public func refresh() async {
        let ticket = feed.begin()
        let savesBefore = savesAccepted
        readsStarted += 1
        let read = readsStarted
        do {
            // The two reads are independent: ask for them together. The status is not asked for here (ADR-5.1).
            async let settingsCall = performer.settings()
            async let reposCall = performer.repos()
            let (got, listed) = try await (settingsCall, reposCall)
            guard feed.accepts(ticket) else { return }
            // A save landed while the settings were on their way: what the service answered to the save is newer.
            if savesBefore == savesAccepted {
                app = got.app
                overrides = got.repoOverrides
                appRead = read
                confirmUnanswered()
            }
            serviceDown = false
            feed.succeeded(listed, at: refreshDate())
        } catch ClientError.notConnected, ClientError.connectionLost, ClientError.timeout {
            guard feed.accepts(ticket) else { return }
            // Keep the last values on screen; the attention list says the service is down.
            serviceDown = true
            feed.clearFailure()
        } catch is CancellationError {
            return  // a cancelled read is not a failure: nothing to show (ADR-4)
        } catch {
            guard feed.accepts(ticket) else { return }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
        }
        let probe = shimProbe
        let checked = await BlockingWork.run(qos: .userInitiated) { probe.check() }
        // A newer refresh may have started and finished while the check ran: its answer stands.
        guard feed.accepts(ticket) else { return }
        shim = checked
        hasLoaded = true
        // The login item is a file, so it is as fresh as this read, whether or not the service answered.
        if let wanted = loginWanted, (login.state() == .on) == wanted {
            loginWanted = nil
            loginError = nil
        }
        rebuild()
    }

    /// Days with no activity before a worktree counts as idle. Whole days, at least 1.
    public func setInactivityDays(_ days: Int) async {
        guard days >= 1 else {
            refuse("Enter a whole number of days, 1 or more.")
            return
        }
        await save(AppSettingsPatch(inactivityDays: days), field: .inactivityDays)
    }

    public func setLowSpaceMode(_ mode: LowSpaceMode) async {
        guard let low = app?.lowSpace, low.mode != mode else { return }
        await save(AppSettingsPatch(lowSpace: try? LowSpaceBuilder.make(mode: mode, minimums: low.volumeMinimums)), field: .lowSpaceMode)
    }

    /// Sets or, with nil, clears the minimum free space of one known volume, in decimal GB.
    public func setMinimum(volumeId: String, gigabytes: Int?) async {
        guard let low = app?.lowSpace, status.lastKnown?.volumes.contains(where: { $0.id == volumeId }) == true else { return }
        if let g = gigabytes, g < 1 {
            refuse("Enter a whole number of GB, 1 or more, or clear the minimum.")
            return
        }
        var mins = low.volumeMinimums.map { ($0.volumeId, $0.minimumFreeBytes) }.filter { $0.0 != volumeId }
        if let g = gigabytes {
            let (bytes, overflow) = g.multipliedReportingOverflow(by: SettingsPresentation.bytesPerGB)
            if overflow {
                refuse("That number is too large.")
                return
            }
            mins.append((volumeId, bytes))
        }
        await save(AppSettingsPatch(lowSpace: try? LowSpaceBuilder.make(mode: low.mode, minimums: mins)), field: .minimum(volumeId: volumeId))
    }

    /// Opens Tadpole at login, or stops. Asked only from the toggle, and only when the login item can be
    /// changed. The service is not told: it stores the setting but does not act on it.
    public func setStartAtLogin(_ on: Bool) async {
        if case .unavailable = login.state() { return }
        saved = nil
        loginWanted = nil
        do {
            try await login.setEnabled(on)
            loginError = nil
            saved = .startAtLogin
        } catch let e as LoginItemError {
            loginError = e.message
        } catch {
            // Never raw error text on screen (issue #526 F9, checklist 5.1).
            loginError = "Start at login could not be changed. Check the switch before trying again."
        }
        if saved != .startAtLogin { loginWanted = on }
        rebuild()
    }

    private func save(_ patch: AppSettingsPatch, field: SettingsField) async {
        guard !isSaving else { return }
        isSaving = true
        saved = nil
        unanswered = nil
        let readsBeforeSend = readsStarted
        defer { isSaving = false }
        do {
            let view = try await performer.set(patch)
            // Show what the service now says, not what was sent.
            app = view.app
            overrides = view.repoOverrides
            savesAccepted += 1
            changeError = nil
            saved = field
            rebuild()
        } catch {
            changeError = RepoActionWording.failure(error)
            if Self.mayHaveBeenMade(error) {
                unanswered = UnansweredChange(patch: patch, field: field, readsBeforeSend: readsBeforeSend)
                // A read may have landed while the change was still waiting.
                confirmUnanswered()
            }
        }
    }

    /// A change refused here, without asking the service.
    private func refuse(_ words: String) {
        saved = nil
        unanswered = nil
        changeError = words
    }

    /// Clears the error of an unanswered change once settings read after it was sent show it.
    private func confirmUnanswered() {
        guard let change = unanswered, appRead > change.readsBeforeSend, let app, Self.shows(app, change.patch) else { return }
        unanswered = nil
        changeError = nil
        saved = change.field
        rebuild()
    }

    /// The request was sent and no usable answer came back. A refusal, or a request never sent, is a true error.
    static func mayHaveBeenMade(_ error: Error) -> Bool {
        switch error as? ClientError {
        case .timeout?, .connectionLost?, .decoding?, .replyTooLarge?: return true
        case .notConnected?, .rpc?, .socketPathTooLong?, nil: return false
        }
    }

    /// `app` holds everything `patch` asked for.
    static func shows(_ app: AppSettings, _ patch: AppSettingsPatch) -> Bool {
        if let days = patch.inactivityDays, days != app.inactivityDays { return false }
        if let low = patch.lowSpace {
            let minimums = { (low: LowSpace) in
                Dictionary(low.volumeMinimums.map { ($0.volumeId, $0.minimumFreeBytes) }, uniquingKeysWith: { a, _ in a })
            }
            if low.mode != app.lowSpace.mode || minimums(low) != minimums(app.lowSpace) { return false }
        }
        return patch.inactivityDays != nil || patch.lowSpace != nil
    }

    /// The inputs changed: the next read of `presentation` makes it again.
    private func rebuild() { inputsVersion += 1 }
}

/// The client models have no public initialisers, so a low-space value is built the way the
/// service would send it: from JSON.
enum LowSpaceBuilder {
    static func make(mode: LowSpaceMode, minimums: [VolumeMinimum]) throws -> LowSpace {
        try make(mode: mode, minimums: minimums.map { ($0.volumeId, $0.minimumFreeBytes) })
    }

    static func make(mode: LowSpaceMode, minimums: [(String, Int)]) throws -> LowSpace {
        let wire: [String: Any] = [
            "mode": mode.rawValue,
            "volume_minimums": minimums.map { ["volume_id": $0.0, "minimum_free_bytes": $0.1] },
        ]
        return try TadpoleCoding.makeDecoder().decode(LowSpace.self, from: JSONSerialization.data(withJSONObject: wire))
    }
}
