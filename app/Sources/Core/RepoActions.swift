import Foundation
import TadpoleClient

/// A repository named in a confirmation, as the list shows it.
public struct RepoRef: Equatable, Sendable {
    public let id: String
    public let name: String
    public let path: String
    /// Worktrees the daemon counts for it, for the wording of "remove".
    public let worktreeCount: Int

    public init(id: String, name: String, path: String, worktreeCount: Int) {
        self.id = id
        self.name = name
        self.path = path
        self.worktreeCount = worktreeCount
    }
}

/// Something the user can ask for on a repository. Each one is confirmed first.
public enum RepoAction: Equatable, Sendable {
    case enroll(path: String, picked: Bool = false)
    case pause(RepoRef)
    case resume(RepoRef)
    /// Removes the registration only. Never deletes files.
    case remove(RepoRef)

    /// A selection can disappear between picking, reviewing and confirming it.
    /// Never reinterpret it as typed text or try another folder.
    public func missingPickError() async -> String? {
        guard case .enroll(let path, picked: true) = self else { return nil }
        let exists = await BlockingWork.run {
            var directory: ObjCBool = false
            return FileManager.default.fileExists(atPath: path, isDirectory: &directory) && directory.boolValue
        }
        return exists ? nil : "The chosen folder could not be found. Choose the folder again."
    }
}

/// The words of a confirmation dialog. A pure function of the action, so the promise
/// "this never deletes files" is a tested string, not something a view might forget.
public struct ActionConfirmation: Equatable, Sendable {
    public let title: String
    /// What the action does, one sentence each.
    public let does: [String]
    /// What it does not do. Always says plainly whether any file is deleted.
    public let doesNot: [String]
    public let confirmLabel: String
    /// Removing a repository from Tadpole is the one action here whose button must never answer Return.
    public let isDestructive: Bool

    public static func make(for action: RepoAction) -> ActionConfirmation {
        switch action {
        case .enroll(let path, _):
            return ActionConfirmation(
                title: "Start managing this repository?",
                does: [
                    "Adds \(path) to Tadpole.",
                    "New worktrees created in it can use copy-on-write clones when that is safe, and plain Git otherwise.",
                    "Writes one small marker file inside its .git folder (tadpole/enabled) so Git knows it is managed.",
                ],
                doesNot: [
                    "Does not change, move or delete any file in your working tree.",
                    "Does not touch the worktrees that already exist.",
                ],
                confirmLabel: "Start managing", isDestructive: false)
        case .pause(let repo):
            return ActionConfirmation(
                title: "Pause \(repo.name)?",
                does: [
                    "From now on new worktrees in \(repo.name) are created by plain Git.",
                    "Tadpole keeps the repository listed so you can resume later.",
                ],
                doesNot: [
                    "Does not delete, move or change any file, branch or worktree.",
                    "Does not touch the worktrees that already exist.",
                ],
                confirmLabel: "Pause", isDestructive: false)
        case .resume(let repo):
            return ActionConfirmation(
                title: "Resume \(repo.name)?",
                does: [
                    "Checks the repository again, then creates new worktrees with clones when that is safe.",
                    "Existing worktrees are looked at again so coverage is up to date.",
                ],
                doesNot: [
                    "Does not delete, move or change any file, branch or worktree.",
                ],
                confirmLabel: "Resume", isDestructive: false)
        case .remove(let repo):
            var does = ["Removes \(repo.name) from Tadpole's list and stops managing it."]
            if repo.worktreeCount > 0 {
                let n = repo.worktreeCount
                does.append(n == 1 ? "1 worktree stops being tracked." : "\(n) worktrees stop being tracked.")
            }
            does.append("New worktrees are created by plain Git, exactly as before you enrolled it.")
            return ActionConfirmation(
                title: "Remove \(repo.name) from Tadpole?",
                does: does,
                doesNot: [
                    "Does not delete the repository, any worktree, branch, commit or file on disk.",
                    "You can enroll it again at any time.",
                ],
                confirmLabel: "Remove from Tadpole", isDestructive: true)
        }
    }
}

/// What the user is told after an action. Plain sentences; the daemon's own words for errors.
public enum RepoActionOutcome: Equatable, Sendable {
    case done(String)
    case failed(String)

    public var message: String {
        switch self {
        case .done(let m), .failed(let m): return m
        }
    }

    public var isFailure: Bool {
        if case .failed = self { return true }
        return false
    }
}

/// Sends the four actions to the daemon. The live one wraps `DaemonClient`; tests use a fake.
public protocol RepoActionsPerformer: Sendable {
    func enroll(path: String) async throws -> EnrollResult
    func pause(repoId: String) async throws -> RepoResult
    func resume(repoId: String) async throws -> ResumeResult
    func remove(repoId: String) async throws -> RepoRemoveResult
}

public struct DaemonRepoActions: RepoActionsPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func enroll(path: String) async throws -> EnrollResult { try await client.reposEnroll(path: path) }
    public func pause(repoId: String) async throws -> RepoResult { try await client.reposPause(repoId: repoId) }
    public func resume(repoId: String) async throws -> ResumeResult { try await client.reposResume(repoId: repoId) }
    public func remove(repoId: String) async throws -> RepoRemoveResult { try await client.reposRemove(repoId: repoId) }
}

/// Words results and errors. Pure, so each sentence is tested.
public enum RepoActionWording {
    /// Why a removal did not happen, in one plain sentence. One copy, shared by remove,
    /// force remove and cleanup so the three screens never say different things.
    /// The service's reason codes are broad (`protected` also covers local files and unmerged
    /// work, `busy` a recent change, `unavailable` a check that could not finish), so each
    /// sentence claims no more than every case behind its code.
    public static func removalReason(_ r: RemovalReason?) -> String {
        switch r {
        case .protected?: return "It is protected or needs review."
        case .busy?: return "It is in use or changed recently."
        case .changed?: return "It changed since it was reviewed. Review it again."
        case .unavailable?: return "Tadpole could not finish checking it."
        case .gitRefused?: return "Git refused to remove it."
        case .error?, nil: return "Something went wrong."
        }
    }

    public static func success(_ r: EnrollResult) -> String {
        if r.repo.availability == .moved {
            return "\(r.repo.displayName) is already enrolled but has moved. Nothing new was added; "
                + "its entry now points at \(r.repo.primaryPath)."
        }
        if r.alreadyEnrolled {
            if let from = r.resolvedFrom, from != r.repo.primaryPath {
                return "That folder belongs to \(r.repo.displayName), which is already enrolled. Nothing new was added."
            }
            return "\(r.repo.displayName) was already enrolled. Nothing new was added."
        }
        return "\(r.repo.displayName) is now managed."
    }

    public static func success(_ r: RepoResult, paused: Bool) -> String {
        paused
            ? "\(r.repo.displayName) is paused. New worktrees use plain Git."
            : "\(r.repo.displayName) is managed again."
    }

    public static func success(_ r: ResumeResult) -> String {
        if r.repo.availability == .moved {
            return "\(r.repo.displayName) cannot be found at its recorded path, so it was not resumed. "
                + "Move it back or enroll its new location."
        }
        return r.reconcileStarted
            ? "\(r.repo.displayName) is managed again. Its worktrees are being checked."
            : "\(r.repo.displayName) is managed again."
    }

    public static func success(_ r: RepoRemoveResult, name: String) -> String {
        let n = r.releasedWorktrees
        let tracked = n == 0 ? "" : " \(n) worktree\(n == 1 ? " is" : "s are") no longer tracked."
        return "\(name) was removed from Tadpole.\(tracked) No file was deleted."
    }

    /// A failed call, in words a person can act on. The daemon's own message is used as is for a
    /// refusal, because the daemon owns what it did and did not change. Developer text (a coding
    /// path, a byte count, an error's own description) never appears here; it is `developerDetails`,
    /// shown only behind a Details control.
    public static func failure(_ error: Error) -> String {
        guard let error = error as? ClientError else { return "Something went wrong. Try again." }
        switch error {
        case .rpc(let e):
            // An older service answers a method it does not have with "Unknown method.": say it plainly (#744 D8).
            if e.data.kind == "not_implemented" || e.data.kind == "method_not_found" {
                return "This version of the Tadpole service does not support that yet."
            }
            return e.message
        case .notConnected:
            // Never sent (issue #521), so nothing can have changed.
            return "The Tadpole service is not running, so nothing was changed. Start it and try again."
        case .connectionLost:
            // Sent, then the connection dropped before the answer (issue #521): the service may
            // already have done it. Same stance as a timeout (checklist 4.3).
            return "The connection to the Tadpole service was lost before it answered. "
                + "The request may have been carried out. Check the list before trying again."
        case .timeout:
            return "The Tadpole service did not answer in time. Check the list before trying again."
        case .decoding, .replyTooLarge:
            // (An answer over the size cap is worded like one the app cannot read until the owner words it: HOLD.)
            // The answer arrived, so the request was sent and may have been carried out: do not promise
            // that nothing changed (checklist 4.3). Same stance as a timeout.
            return "The Tadpole service sent an answer this app does not understand. "
                + "It may be a different version. Check the list before trying again."
        case .socketPathTooLong:
            // Fails before anything is sent, so nothing can have changed.
            return "This app could not reach the Tadpole service. Nothing was changed."
        }
    }

    /// A failed removal confirm (normal, force or cleanup). After a lost connection or an
    /// unreadable reply the removal was sent and may have run, so the folders may be partly or
    /// fully deleted (issue #521). Every other case reads as `failure(_:)`.
    public static func removalFailure(_ error: Error, several: Bool = false) -> String {
        switch error as? ClientError {
        case .connectionLost?, .decoding?, .replyTooLarge?:
            return several
                ? "The service stopped answering while removing. The worktrees may be partly or fully deleted. Check the list before trying again."
                : "The service stopped answering while removing. The folder may be partly or fully deleted. Check it before trying again."
        default:
            return failure(error)
        }
    }

    /// The technical text behind `failure(_:)`, for a Details disclosure. Nil when the plain words
    /// already say everything there is to say (a refusal from the daemon, a stopped service).
    public static func developerDetails(_ error: Error) -> String? {
        guard let error = error as? ClientError else { return String(describing: error) }
        switch error {
        case .decoding, .socketPathTooLong: return error.description
        case .rpc, .notConnected, .connectionLost, .timeout, .replyTooLarge: return nil
        }
    }
}
