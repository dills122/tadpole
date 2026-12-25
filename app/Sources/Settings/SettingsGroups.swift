import SwiftUI

/// Which Settings page is shown (#1000). Stub.
public enum SettingsLayout: String, Sendable {
    case folds, groups
    public static let defaultsKey = "tadpole.settings.layout"
    public static func saved(in defaults: UserDefaults = .standard) -> SettingsLayout { .folds }
    var foldedSections: [SettingsSection] { SettingsSection.allCases }
}

/// The four headed groups. Stub.
enum SettingsGroup: CaseIterable {
    case general, cleanup, lowSpace, updates
    var title: String { "" }
    var replaces: SettingsSection? { nil }
}

/// Stub.
public struct SettingsGroupsView: View {
    public init(
        presentation: SettingsPresentation, saved: SettingsField? = nil, isSaving: Bool = false,
        onStartAtLogin: @escaping (Bool) -> Void = { _ in }, onInactivityDays: @escaping (Int) -> Void = { _ in },
        onMinimum: @escaping (String, Int?) -> Void = { _, _ in }, info: AboutModel? = nil, daysText: String? = nil,
        minimumText: [String: String] = [:]
    ) {}

    public var body: some View { EmptyView() }

    static func daysProblem(_ text: String, saved: Int) -> String? { nil }
    static func daysToSave(_ text: String, saved: Int, isSaving: Bool) -> Int? { nil }
}
