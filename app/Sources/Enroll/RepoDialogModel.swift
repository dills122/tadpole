import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// Where coverage comes from. The live one asks the daemon; tests use a fake or the stub.
public protocol CoverageSource: Sendable {
    func load() async throws -> (status: StatusResult, repos: [Repo])
}

/// Coverage is worded from the status, and the status has one owner (ADR-5.1). The dialog wants the service's word at the
/// moment it opens, so the store reads once for it: the read goes through the store, which applies the answer, so the
/// badge and the pages show it too.
public struct DaemonCoverageSource: CoverageSource {
    let client: DaemonClient
    let status: StatusStore
    public init(client: DaemonClient, status: StatusStore) {
        self.client = client
        self.status = status
    }

    public func load() async throws -> (status: StatusResult, repos: [Repo]) {
        async let answer = status.read()
        async let list = client.reposList()
        return try await (answer, list.repos)
    }
}

/// The dialog for enroll, pause, resume and remove-from-Tadpole. One flow for all four:
/// (enroll only) choose a folder -> review -> confirm -> result. Review shows what the
/// action does and does not do (`ActionConfirmation`), launcher coverage, and what the
/// other kinds of removal would do. Nothing reaches the daemon before `confirm()`.
@MainActor
@Observable
public final class RepoDialogModel {
    public enum Phase: Equatable, Sendable {
        case closed
        /// Enroll only. `error` is set after a path that cannot be sent.
        case choosingPath(error: String?)
        case reviewing
        case performing
        case finished(RepoActionOutcome, coverage: [String])
    }

    public private(set) var phase: Phase = .closed
    public private(set) var action: RepoAction?
    public private(set) var confirmation: ActionConfirmation?
    /// Nil while loading or when the daemon could not answer (see `coverageError`).
    public private(set) var coverage: CoverageExplanation?
    public private(set) var coverageError: String?
    /// Which of the three removal kinds this dialog is, for the "what is the difference" block.
    public private(set) var guideKind: RemovalChoiceKind?

    @ObservationIgnored private let actions: RepoActionsPerformer
    @ObservationIgnored private let source: CoverageSource
    /// Bumped every time the dialog opens or closes. An answer that was asked for in an
    /// earlier session is dropped, so a cancelled dialog's coverage never shows in the next.
    @ObservationIgnored private var session = 0

    public init(actions: RepoActionsPerformer, coverage: CoverageSource) {
        self.actions = actions
        self.source = coverage
    }

    public var isOpen: Bool { phase != .closed }

    /// The two removal kinds this dialog is not, for display under the confirmation.
    public var otherChoices: [RemovalChoice] { guideKind.map(RemovalGuide.alternatives(to:)) ?? [] }

    // MARK: Opening

    public func startEnroll() {
        guard !isOpen else { return }
        reset()
        phase = .choosingPath(error: nil)
    }

    /// Enroll: validates the typed or chosen path, then moves to review. A path that cannot
    /// be absolute is refused here, before anything is sent.
    public func submitPath(_ raw: String) async {
        await submitPath(.typed(raw))
    }

    public func submitPath(_ input: EnrollPath) async {
        guard case .choosingPath = phase else { return }
        guard let action = input.action else {
            phase = .choosingPath(error: "Enter the full path of the folder, starting with / or ~.")
            return
        }
        let mine = session
        let error = await action.missingPickError()
        guard mine == session, case .choosingPath = phase else { return }
        if let error {
            phase = .choosingPath(error: error)
            return
        }
        await review(action, repo: nil)
    }

    /// Pause, resume or remove from Tadpole, for a repository in the list.
    public func open(_ action: RepoAction, repo: Repo? = nil) async {
        guard !isOpen else { return }
        if case .enroll = action { return }
        reset()
        await review(action, repo: repo)
    }

    private func review(_ action: RepoAction, repo: Repo?) async {
        self.action = action
        confirmation = ActionConfirmation.make(for: action)
        guideKind = {
            switch action {
            case .pause: return .disable
            case .remove: return .removeFromApp
            case .enroll, .resume: return nil
            }
        }()
        phase = .reviewing
        await loadCoverage(repoId: repoId(of: action), fallback: repo)
    }

    private func repoId(of action: RepoAction) -> String? {
        switch action {
        case .pause(let r), .resume(let r), .remove(let r): return r.id
        case .enroll: return nil
        }
    }

    private func loadCoverage(repoId: String?, fallback: Repo?) async {
        let mine = session
        do {
            let loaded = try await source.load()
            guard mine == session else { return }
            let repo = repoId.flatMap { id in loaded.repos.first { $0.id == id } } ?? fallback
            coverage = CoverageExplanation.make(status: loaded.status, repo: repo)
            coverageError = nil
        } catch is CancellationError {
            return  // a cancelled read is not a failure: nothing to show (ADR-4)
        } catch {
            guard mine == session else { return }
            coverage = nil
            coverageError = "Coverage could not be read right now. " + RepoActionWording.failure(error)
        }
    }

    // MARK: Deciding

    public func cancel() { reset() }

    /// Closes a finished dialog.
    public func close() { reset() }

    /// Sends exactly the reviewed action. A second call while performing does nothing.
    public func confirm() async {
        guard phase == .reviewing, let action else { return }
        phase = .performing
        let mine = session
        do {
            switch action {
            case .enroll(let path, _):
                let error = await action.missingPickError()
                guard mine == session else { return }
                if let error {
                    finish(session: mine, .failed(error), coverage: [])
                    return
                }
                let r = try await actions.enroll(path: path)
                finish(session: mine, .done(RepoActionWording.success(r)), coverage: CoverageExplanation.repoLines(r.repo.counts))
            case .pause(let repo):
                let r = try await actions.pause(repoId: repo.id)
                finish(session: mine, .done(RepoActionWording.success(r, paused: true)), coverage: [])
            case .resume(let repo):
                let r = try await actions.resume(repoId: repo.id)
                finish(session: mine, .done(RepoActionWording.success(r)), coverage: CoverageExplanation.repoLines(r.repo.counts))
            case .remove(let repo):
                let r = try await actions.remove(repoId: repo.id)
                finish(session: mine, .done(RepoActionWording.success(r, name: repo.name)), coverage: [])
            }
        } catch {
            finish(session: mine, .failed(RepoActionWording.failure(error)), coverage: [])
        }
    }

    private func finish(session mine: Int, _ outcome: RepoActionOutcome, coverage: [String]) {
        guard mine == session else { return }
        phase = .finished(outcome, coverage: coverage)
    }

    private func reset() {
        session += 1
        phase = .closed
        action = nil
        confirmation = nil
        coverage = nil
        coverageError = nil
        guideKind = nil
    }
}
