import SwiftUI
import TadpoleUI

/// Which Settings page is shown (Settings B, #1000, part of #992). Today's page stays the default until the groups pass
/// the Mac checks (#1005). `defaults write io.github.dills122.tadpole tadpole.settings.layout groups` turns the groups on
/// and `defaults delete io.github.dills122.tadpole tadpole.settings.layout` goes back; neither needs a new build.
public enum SettingsLayout: String, Sendable {
    /// The everyday controls, then what is changed rarely, folded (owner decision 2026-12-15).
    case folds
    /// Four headed groups: General, Cleanup, Low free space and Updates. What has no confirmed new home stays folded below.
    case groups

    public static let defaultsKey = "tadpole.settings.layout"

    public static func saved(in defaults: UserDefaults = .standard) -> SettingsLayout {
        defaults.string(forKey: defaultsKey).flatMap(SettingsLayout.init(rawValue:)) ?? .folds
    }

    /// The folded sections this page draws: under the groups, only those no group shows in full.
    var foldedSections: [SettingsSection] {
        switch self {
        case .folds: SettingsSection.allCases
        case .groups: SettingsSection.allCases.filter { section in !SettingsGroup.allCases.contains { $0.replaces == section } }
        }
    }
}

/// The four groups, in the order shown.
enum SettingsGroup: CaseIterable {
    case general, cleanup, lowSpace, updates

    var title: String {
        switch self {
        case .general: "General"
        case .cleanup: "Cleanup"
        case .lowSpace: SettingsSection.lowSpace.title
        case .updates: AboutStrings.updateTitle.text
        }
    }

    /// The folded section whose words and controls the group shows in full.
    var replaces: SettingsSection? {
        switch self {
        case .general: nil
        case .cleanup: .cleanup
        case .lowSpace: .lowSpace
        case .updates: .updateNote
        }
    }
}

/// General, Cleanup and Low free space. The fourth group, Updates, is `UpdatesSectionView` with its heading and full
/// note: it needs no service, so the page draws it even while these three cannot load.
public struct SettingsGroupsView: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    /// A change is on its way to the service: the buttons and Return wait, and the typed text stays.
    let isSaving: Bool
    let onStartAtLogin: (Bool) -> Void
    let onInactivityDays: (Int) -> Void
    let onMinimum: (String, Int?) -> Void
    let info: AboutModel?

    /// What is typed in the days field. Nil shows the saved number.
    @State private var daysText: String?
    @State private var minimumText: [String: String]

    public init(
        presentation: SettingsPresentation, saved: SettingsField? = nil, isSaving: Bool = false,
        onStartAtLogin: @escaping (Bool) -> Void = { _ in }, onInactivityDays: @escaping (Int) -> Void = { _ in },
        onMinimum: @escaping (String, Int?) -> Void = { _, _ in }, info: AboutModel? = nil, daysText: String? = nil,
        minimumText: [String: String] = [:]
    ) {
        self.presentation = presentation
        self.saved = saved
        self.isSaving = isSaving
        self.onStartAtLogin = onStartAtLogin
        self.onInactivityDays = onInactivityDays
        self.onMinimum = onMinimum
        self.info = info
        self._daysText = State(initialValue: daysText)
        self._minimumText = State(initialValue: minimumText)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if presentation.isServiceDown { ServiceDownBanner() }
            UISection(SettingsGroup.general.title) {
                StartAtLoginControls(
                    presentation: presentation, saved: saved, onStartAtLogin: onStartAtLogin, info: info)
            }
            Divider()
            UISection(SettingsGroup.cleanup.title) { cleanup }
            Divider()
            UISection(SettingsGroup.lowSpace.title) {
                LowSpaceRows(
                    presentation: presentation, saved: saved, isSaving: isSaving, text: $minimumText, onMinimum: onMinimum)
                // Today's folded line says this; without it only the general policy would be left.
                if presentation.volumes.isEmpty { Text(presentation.lowSpaceSummary).uiExplanation() }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: Idle days

    @ViewBuilder private var cleanup: some View {
        if let days = presentation.inactivityDays {
            let typed = daysText ?? String(days)
            let problem = Self.daysProblem(typed, saved: days)
            HStack(spacing: UISpacing.betweenRows) {
                // The field's own label says this to VoiceOver.
                Text("Flag a worktree as idle after").font(UIType.font(.body)).accessibilityHidden(true)
                UINumberField(
                    "Flag a worktree as idle after this many days",
                    text: Binding(get: { daysText ?? String(days) }, set: { daysText = $0 }),
                    placeholder: "e.g. 30", unit: typed.trimmingCharacters(in: .whitespaces) == "1" ? "day" : "days",
                    onSubmit: { setDays(saved: days) })
                    .accessibilityHint(problem ?? "")
                Button("Set days") { setDays(saved: days) }
                    .disabled(Self.daysToSave(typed, saved: days, isSaving: isSaving) == nil)
                // Beside a draft the mark would claim a number that was never saved, also after a late confirmation.
                if typed.trimmingCharacters(in: .whitespaces) == String(days) {
                    SavedMark(saved: saved, field: .inactivityDays)
                }
                Spacer(minLength: 0)
            }
            if let problem {
                UIToneLabel(problem, symbol: "exclamationmark.triangle", tone: .caution).uiWrapping()
            }
            // Every word of today's "Cleanup details": how many days, who uses their own number, and that idle alone
            // never makes a worktree ready to remove.
            Text(presentation.inactivityText).uiExplanation().textSelection(.enabled)
        } else {
            Text("Waiting for the Tadpole service to say how many days.").uiExplanation()
        }
    }

    private func setDays(saved: Int) {
        let typed = daysText ?? String(saved)
        // Return on text that cannot be saved: the text stays, and the reason under the field is read out.
        if let why = Self.daysProblem(typed, saved: saved) { AccessibilityNotification.Announcement(why).post() }
        guard let days = Self.daysToSave(typed, saved: saved, isSaving: isSaving) else { return }
        onInactivityDays(days)
        daysText = nil
    }

    /// Why the typed number of days cannot be saved, or nil. The saved number and an empty field are not judged.
    static func daysProblem(_ text: String, saved: Int) -> String? {
        let typed = text.trimmingCharacters(in: .whitespaces)
        guard !typed.isEmpty, typed != String(saved) else { return nil }
        if let days = Int(typed), SettingsPresentation.inactivityDaysRange.contains(days) { return nil }
        return "Enter a whole number of days from 1 to 10,000."
    }

    /// The number the button or Return would save now, or nil.
    static func daysToSave(_ text: String, saved: Int, isSaving: Bool) -> Int? {
        guard !isSaving, daysProblem(text, saved: saved) == nil,
              let days = Int(text.trimmingCharacters(in: .whitespaces)), days != saved else { return nil }
        return days
    }
}
