import Foundation

/// The parts of Settings that are folded behind one line (owner decision 2026-12-15, variant B of the design review):
/// what is changed rarely. The everyday controls (start at login, idle days, the update check) are never folded.
public enum SettingsSection: String, CaseIterable, Sendable {
    case lowSpace, paused, cleanup, shim, updateNote, help

    public var title: String {
        switch self {
        case .lowSpace: return "Low free space"
        case .paused: return "Paused repositories"
        case .cleanup: return "Cleanup details"
        case .shim: return "Git shim"
        case .updateNote: return "What an update check sends"
        case .help: return "Help and information"
        }
    }
}

/// Which folded sections are open. Every one starts folded each time the page is opened, except one that needs a look,
/// which opens itself until the person folds it; nothing is remembered once the page is left. A value, so the rule is
/// tested without a view, and the open state is worked out when read, so drawing never changes it.
public struct SettingsFolds: Equatable, Sendable {
    private var opened: Set<SettingsSection> = []
    private var folded: Set<SettingsSection> = []

    public init() {}

    /// Open when the person opened it, or when it needs a look and the person has not folded it since the page opened.
    public func isOpen(_ section: SettingsSection, needsLook: Bool) -> Bool {
        opened.contains(section) || (needsLook && !folded.contains(section))
    }

    public mutating func set(_ section: SettingsSection, open: Bool) {
        if open {
            opened.insert(section)
            folded.remove(section)
        } else {
            opened.remove(section)
            folded.insert(section)
        }
    }

    /// The page was opened again: back to folded, nothing remembered.
    public mutating func reset() { self = SettingsFolds() }
}

/// What each folded line says while folded, and whether it carries a marker. Pure.
public extension SettingsPresentation {
    /// "/: 182.4 GB free · /Volumes/Work: offline".
    var lowSpaceSummary: String {
        volumes.isEmpty ? "No volume reported yet" : volumes.map { "\($0.name): \($0.freeText)" }.joined(separator: " · ")
    }

    /// Said on the folded line and on the row of a volume under its minimum.
    static let belowMinimumWords = "Below minimum"

    /// A volume is below its minimum: a marker on the folded line, and the section opens itself.
    var lowSpaceNeedsLook: Bool { volumes.contains(where: \.isBelowMinimum) }

    /// "None", "1: renderer", "2: renderer, tools"; "Loading" or "Not known" before the service has answered.
    var pausedSummary: String {
        switch pausedKnowledge {
        case .loading: return "Loading"
        case .notKnown: return "Not known"
        case .known:
            return pausedRows.isEmpty ? "None" : "\(pausedRows.count): " + pausedRows.map(\.name).joined(separator: ", ")
        }
    }

    /// "1 repository uses its own number", or nothing when every repository uses the setting above.
    var cleanupSummary: String? { overridesLine.map { String($0.dropLast()) } }

    /// The marker words of a folded line that needs a look, nil when it needs none.
    func marker(_ section: SettingsSection) -> String? {
        switch section {
        case .lowSpace:
            // A volume below its minimum first; else a saved "decline new worktrees" that has no effect yet (#371), whose
            // sentence is inside the fold and must not be hidden without a mark.
            if lowSpaceNeedsLook { return Self.belowMinimumWords }
            return lowSpaceMode == .decline ? "Saved choice has no effect yet" : nil
        case .shim: return shimNeedsLook ? shimSummary : nil
        case .paused, .cleanup, .updateNote, .help: return nil
        }
    }

    func needsLook(_ section: SettingsSection) -> Bool { marker(section) != nil }

    func summary(_ section: SettingsSection) -> String? {
        switch section {
        case .lowSpace: return lowSpaceSummary
        case .paused: return pausedSummary
        case .cleanup: return cleanupSummary
        case .shim: return shimNeedsLook ? nil : shimSummary
        case .updateNote: return nil
        case .help: return "License, report a problem, links"
        }
    }
}
