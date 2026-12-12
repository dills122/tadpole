import Foundation
import Observation
import TadpoleClient
import TadpoleRepos
import TadpoleUI

/// `settings.get`, `settings.set`, `diagnostics.status` and `repos.list`. The live one
/// wraps `DaemonClient`; tests use a fake.
public protocol SettingsPerformer: Sendable {
    func settings() async throws -> SettingsGetResult
    func status() async throws -> StatusResult
    func repos() async throws -> [Repo]
    func set(_ app: AppSettingsPatch) async throws -> SettingsView
}

public struct DaemonSettingsPerformer: SettingsPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func settings() async throws -> SettingsGetResult { try await client.settingsGet() }
    public func status() async throws -> StatusResult { try await client.status() }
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
public final class SettingsModel {
    public private(set) var presentation: SettingsPresentation = .empty
    public private(set) var hasLoaded = false
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public private(set) var lastUpdated: Date?
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last load failed for a reason other than the service being down.
    public private(set) var loadError: String?
    /// Technical text behind `loadError`, shown only behind a Details control.
    public private(set) var loadErrorDetails: String?
    /// Set when the last change was refused or failed. The shown values stay the service's.
    public private(set) var changeError: String?
    public private(set) var isSaving = false
    /// The control whose change the service last accepted, for a "Saved" mark beside it. Cleared by the next change.
    public private(set) var saved: SettingsField?
    /// Set when the login item could not be changed; the toggle shows what is true now.
    public private(set) var loginError: String?

    @ObservationIgnored private let performer: SettingsPerformer
    @ObservationIgnored private let shimProbe: ShimProbe
    @ObservationIgnored private let login: LoginItemControl
    @ObservationIgnored private var app: AppSettings?
    @ObservationIgnored private var overrides: [RepoOverride] = []
    @ObservationIgnored private var status: StatusResult?
    @ObservationIgnored private var repos: [Repo] = []
    @ObservationIgnored private var serviceDown = false
    /// Only the newest refresh may apply its answer (parallel Refresh clicks, issue #677 F7).
    @ObservationIgnored private var newest = NewestAnswer()
    /// Counts the saves the service has accepted. A refresh whose settings were read before a save landed must not put
    /// them back, or the next edit would send the whole low-space value built from them and erase the save (issue #721).
    @ObservationIgnored private var savesAccepted = 0
    /// The last shim check. It reads files (a whole copy of Git and of the shim), so it runs off the main actor once per
    /// refresh, and every rebuild uses this answer.
    @ObservationIgnored private var shim: ShimState = .notFound(firstGit: nil)

    public init(
        performer: SettingsPerformer, shim: ShimProbe = PathShimProbe(), login: LoginItemControl = UnavailableLoginItem()
    ) {
        self.performer = performer
        self.shimProbe = shim
        self.login = login
    }

    /// How a burst of events is waited out. Tests replace it, so that no clock is involved.
    @ObservationIgnored var refreshSleeper: RefreshCoalescer.Sleeper = { try? await Task.sleep(for: $0) }
    @ObservationIgnored private var eventTask: Task<Void, Never>?
    @ObservationIgnored private var eventRefresh: RefreshCoalescer?

    /// Reads again (after `refreshNow`'s first read) whenever the service connects, says its attention, settings or
    /// repositories changed, or asks for a resync. Events are hints: a burst becomes one read and at most one more.
    /// Without this the page keeps "The Tadpole service is not running" after the service is back (audit item J, #722).
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        eventTask?.cancel()
        eventRefresh?.cancel()
        let coalescer = RefreshCoalescer(sleeper: refreshSleeper) { [weak self] in await self?.refresh() }
        eventRefresh = coalescer
        eventTask = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                guard !Task.isCancelled else { return }
                switch event {
                case .connected, .notification(.resync), .notification(.attentionChanged), .notification(.settingsChanged),
                    .notification(.repoChanged):
                    coalescer.request()
                case .notification(.worktreeChanged):
                    break
                }
            }
        }
    }

    /// Ends the observation: no more reads from events.
    public func stop() {
        eventTask?.cancel()
        eventTask = nil
        eventRefresh?.cancel()
        eventRefresh = nil
    }

    public func refresh() async {
        let ticket = newest.begin()
        let savesBefore = savesAccepted
        do {
            // The three reads are independent: ask for them together.
            async let statusCall = performer.status()
            async let settingsCall = performer.settings()
            async let reposCall = performer.repos()
            let (s, got, listed) = try await (statusCall, settingsCall, reposCall)
            guard newest.accepts(ticket) else { return }
            // A save landed while the settings were on their way: what the service answered to the save is newer.
            if savesBefore == savesAccepted {
                app = got.app
                overrides = got.repoOverrides
            }
            repos = listed
            status = s
            serviceDown = false
            lastUpdated = refreshDate()
            loadError = nil
            loadErrorDetails = nil
        } catch ClientError.notConnected, ClientError.connectionLost, ClientError.timeout {
            guard newest.accepts(ticket) else { return }
            // Keep the last values on screen; the attention list says the service is down.
            serviceDown = true
            loadError = nil
            loadErrorDetails = nil
        } catch {
            guard newest.accepts(ticket) else { return }
            loadError = RepoActionWording.failure(error)
            loadErrorDetails = RepoActionWording.developerDetails(error)
        }
        let probe = shimProbe
        let checked = await BlockingWork.run(qos: .userInitiated) { probe.check() }
        // A newer refresh may have started and finished while the check ran: its answer stands.
        guard newest.accepts(ticket) else { return }
        shim = checked
        hasLoaded = true
        rebuild()
    }

    /// Days with no activity before a worktree counts as idle. Whole days, at least 1.
    public func setInactivityDays(_ days: Int) async {
        guard days >= 1 else {
            saved = nil
            changeError = "Enter a whole number of days, 1 or more."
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
        guard let low = app?.lowSpace, status?.volumes.contains(where: { $0.id == volumeId }) == true else { return }
        if let g = gigabytes, g < 1 {
            saved = nil
            changeError = "Enter a whole number of GB, 1 or more, or clear the minimum."
            return
        }
        var mins = low.volumeMinimums.map { ($0.volumeId, $0.minimumFreeBytes) }.filter { $0.0 != volumeId }
        if let g = gigabytes {
            let (bytes, overflow) = g.multipliedReportingOverflow(by: SettingsPresentation.bytesPerGB)
            if overflow {
                saved = nil
                changeError = "That number is too large."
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
        rebuild()
    }

    private func save(_ patch: AppSettingsPatch, field: SettingsField) async {
        guard !isSaving else { return }
        isSaving = true
        saved = nil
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
        }
    }

    private func rebuild() {
        presentation = .make(
            app: app, overrides: overrides, status: status, repos: repos, shim: shim, serviceDown: serviceDown,
            login: login.state())
    }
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
