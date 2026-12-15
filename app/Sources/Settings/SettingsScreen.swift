import SwiftUI
import TadpoleClient
import TadpoleUI

/// Settings: a grouped form (docs/design/app-ui.md 4.6.9). What needs a look is on the Attention screen.
public struct SettingsScreen: View {
    let model: SettingsModel
    let onResume: (String) -> Void
    /// Opens About. Nil hides the button (previews, tests).
    let onAbout: (() -> Void)?
    /// The Updates section (moved from About, 2026-12-11). Nil hides it (previews, tests).
    let updates: UpdatesModel?
    /// Help and information's facts and links. Nil hides it (previews, tests).
    let info: AboutModel?

    public init(
        model: SettingsModel, onResume: @escaping (String) -> Void = { _ in }, onAbout: (() -> Void)? = nil,
        updates: UpdatesModel? = nil, info: AboutModel? = nil
    ) {
        self.model = model
        self.onResume = onResume
        self.onAbout = onAbout
        self.updates = updates
        self.info = info
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let e = model.loadError {
                InlineBanner(tone: .caution, message: e, details: model.loadErrorDetails)
            }
            if let e = model.changeError {
                InlineBanner(tone: .caution, message: e)
            }
            if let e = model.loginError {
                InlineBanner(tone: .caution, message: e)
            }
            if model.hasLoaded {
                SettingsContentView(
                    presentation: model.presentation, saved: model.saved, isSaving: model.isSaving,
                    onResume: onResume, onStartAtLogin: { on in Task { await model.setStartAtLogin(on) } },
                    onInactivityDays: { d in Task { await model.setInactivityDays(d) } },
                    onMode: { m in Task { await model.setLowSpaceMode(m) } },
                    onMinimum: { id, g in Task { await model.setMinimum(volumeId: id, gigabytes: g) } })
            } else if model.loadError == nil {
                LoadingRow("Loading settings")
            }
            // Updates and Help and information need no service: shown even while it is down and the form could not load.
            if let updates {
                Divider()
                UpdatesSectionView(model: updates).frame(maxWidth: .infinity, alignment: .leading)
            }
            if let info {
                Divider()
                HelpInfoSectionView(presentation: info.helpInfo, open: { info.openLink(id: $0) })
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            // About is always reachable, even while the service is down and the form could not load.
            if let onAbout {
                Button(AboutStrings.settingsButton.text, action: onAbout)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .updatedAt(model.lastUpdated)
    }
}

/// The pure content, so a render test needs no model or daemon.
public struct SettingsContentView: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    /// A change is on its way to the service. The stepper waits: a click made now would be dropped.
    let isSaving: Bool
    let onResume: (String) -> Void
    let onStartAtLogin: (Bool) -> Void
    let onInactivityDays: (Int) -> Void
    let onMode: (LowSpaceMode) -> Void
    let onMinimum: (String, Int?) -> Void

    /// What is typed in a minimum field. A field starts with the saved value in it, so it reads as editable;
    /// its button is enabled only when the text differs from what is saved and is a whole number.
    @State private var minimumText: [String: String] = [:]

    public init(
        presentation: SettingsPresentation, saved: SettingsField? = nil, isSaving: Bool = false,
        onResume: @escaping (String) -> Void = { _ in }, onStartAtLogin: @escaping (Bool) -> Void = { _ in },
        onInactivityDays: @escaping (Int) -> Void = { _ in }, onMode: @escaping (LowSpaceMode) -> Void = { _ in },
        onMinimum: @escaping (String, Int?) -> Void = { _, _ in }
    ) {
        self.presentation = presentation
        self.saved = saved
        self.isSaving = isSaving
        self.onResume = onResume
        self.onStartAtLogin = onStartAtLogin
        self.onInactivityDays = onInactivityDays
        self.onMode = onMode
        self.onMinimum = onMinimum
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            cleanup
            Divider()
            lowSpace
            Divider()
            paused
            Divider()
            startup
            Divider()
            section("Git shim", presentation.shimText)
            if presentation.isServiceDown {
                Divider()
                section("Tadpole service", ServiceGuidance.start + " " + ServiceGuidance.stop)
            }
        }
        // No width of its own: the form fills the page's column like every other screen (FIX-PAGE-WIDTH).
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func section(_ title: String, _ text: String) -> some View {
        UISection(title) { Text(text).uiExplanation().textSelection(.enabled) }
    }

    /// "Saved" beside the control the service last accepted a change for.
    @ViewBuilder private func savedMark(_ field: SettingsField) -> some View {
        if saved == field {
            UIToneLabel("Saved", symbol: "checkmark", tone: .good, font: UIType.font(.subheadline))
        }
    }

    /// A number field's button is enabled only when there is something to save: the text is a
    /// whole number and differs from what is saved.
    static func canSave(_ text: String, saved: Int?) -> Bool {
        guard let value = Int(text.trimmingCharacters(in: .whitespaces)) else { return false }
        return value != saved
    }

    /// Set minimum, and Return in the field, work only when there is a change to save and no other save is running.
    /// The model refuses a second save, so a button left on would clear the draft and drop the change silently (#726 H).
    static func canSetMinimum(_ text: String, saved: Int?, isSaving: Bool) -> Bool {
        !isSaving && canSave(text, saved: saved)
    }

    /// Clear waits for a running save for the same reason.
    static func canClearMinimum(isSaving: Bool) -> Bool { !isSaving }

    // MARK: Cleanup

    private var cleanup: some View {
        UISection("Cleanup") {
            if let days = presentation.inactivityDays {
                HStack(spacing: UISpacing.betweenRows) {
                    Stepper(
                        "Flag a worktree as idle after \(days) day\(days == 1 ? "" : "s")",
                        value: Binding(get: { days }, set: { onInactivityDays($0) }), in: SettingsPresentation.inactivityDaysRange)
                        .disabled(isSaving)
                    savedMark(.inactivityDays)
                    Spacer(minLength: 0)
                }
                Text(presentation.inactivityText).uiExplanation()
            } else {
                Text("Waiting for the Tadpole service to say how many days.").uiExplanation()
            }
        }
    }

    // MARK: Paused repositories

    private var paused: some View {
        UISection("Paused repositories") {
            if presentation.pausedRows.isEmpty {
                Text(presentation.pausedText).uiExplanation()
            } else {
                Text("New worktrees in these repositories use plain Git. Existing ones keep working.").uiExplanation()
                ForEach(presentation.pausedRows) { r in
                    HStack(spacing: UISpacing.betweenRows) {
                        Text(r.name).font(UIType.font(.body).weight(.medium)).uiPathLine()
                        Spacer(minLength: UISpacing.betweenRows)
                        Button("Resume…") { onResume(r.id) }
                            .accessibilityLabel("Resume \(r.name)")
                    }
                }
            }
        }
    }

    // MARK: Start at login

    private var startup: some View {
        UISection("Startup") {
            HStack(spacing: UISpacing.betweenRows) {
                Toggle(
                    "Start Tadpole at login",
                    isOn: Binding(get: { presentation.startup.isOn }, set: { onStartAtLogin($0) }))
                    .toggleStyle(.switch)
                    .disabled(!presentation.startup.canChange)
                savedMark(.startAtLogin)
                Spacer(minLength: 0)
            }
            Text(presentation.startup.text).uiExplanation()
        }
    }

    // MARK: Low free space

    private func minimum(_ v: SettingsPresentation.VolumeRow) -> String {
        Self.fieldText(v, edited: minimumText[v.id])
    }

    /// What the minimum field holds: what the person typed, else the saved value exactly (a minimum set from the command
    /// line can be 1.6 GB; showing 2 would offer a value that cannot be saved over it).
    static func fieldText(_ v: SettingsPresentation.VolumeRow, edited: String?) -> String {
        edited ?? v.minimumFieldText ?? ""
    }

    private func minimumValue(_ v: SettingsPresentation.VolumeRow) -> Int? {
        Int(minimum(v).trimmingCharacters(in: .whitespaces))
    }

    private func canSetMinimum(_ v: SettingsPresentation.VolumeRow) -> Bool {
        Self.canSetMinimum(minimum(v), saved: v.minimumGB, isSaving: isSaving)
    }

    private func setMinimum(_ v: SettingsPresentation.VolumeRow) {
        guard canSetMinimum(v), let value = minimumValue(v) else { return }
        onMinimum(v.id, value)
        minimumText[v.id] = nil
    }

    private var lowSpace: some View {
        UISection("Low free space") {
            // No mode picker: its decline choice promised protection nothing gives yet (issue #371). The stored
            // setting and `onMode` stay, so the choice returns when the shim enforces it.
            Text(presentation.lowSpaceText).uiExplanation()
            ForEach(presentation.volumes) { v in
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text("\(v.name): \(v.freeText)").font(UIType.font(.body).weight(.medium)).uiPathLine()
                    if v.isBelowMinimum {
                        UIToneLabel(v.minimumText, symbol: "exclamationmark.triangle", tone: .caution).uiWrapping()
                    } else {
                        Text(v.minimumText).uiExplanation()
                    }
                    HStack(spacing: UISpacing.betweenRows) {
                        UINumberField(
                            "Minimum free GB for \(v.name)",
                            text: Binding(get: { minimum(v) }, set: { minimumText[v.id] = $0 }),
                            placeholder: "e.g. 20", unit: "GB", onSubmit: { setMinimum(v) })
                        Button("Set minimum") { setMinimum(v) }.disabled(!canSetMinimum(v))
                            .accessibilityLabel(v.setMinimumLabel)
                        if v.hasMinimum {
                            Button("Clear") {
                                guard Self.canClearMinimum(isSaving: isSaving) else { return }
                                onMinimum(v.id, nil)
                                minimumText[v.id] = nil
                            }
                            .disabled(!Self.canClearMinimum(isSaving: isSaving))
                            .accessibilityLabel(v.clearMinimumLabel)
                        }
                        savedMark(.minimum(volumeId: v.id))
                        Spacer(minLength: 0)
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(v.name)
            }
        }
    }
}
