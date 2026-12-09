import SwiftUI
import TadpoleClient
import TadpoleUI

/// Settings and attention. Attention comes first: those are the things to act on.
public struct SettingsScreen: View {
    let model: SettingsModel

    public init(model: SettingsModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let e = model.loadError {
                InlineBanner(tone: .caution, message: e)
            }
            if let e = model.changeError {
                InlineBanner(tone: .caution, message: e)
            }
            if model.hasLoaded {
                SettingsContentView(
                    presentation: model.presentation,
                    onInactivityDays: { d in Task { await model.setInactivityDays(d) } },
                    onMode: { m in Task { await model.setLowSpaceMode(m) } },
                    onMinimum: { id, g in Task { await model.setMinimum(volumeId: id, gigabytes: g) } })
            } else if model.loadError == nil {
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Loading settings").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The pure content, so a render test needs no model or daemon.
public struct SettingsContentView: View {
    /// The widest the form gets in the window (docs/design/app-ui.md 4.2: a readable line length).
    static let maxWidth: CGFloat = 640

    let presentation: SettingsPresentation
    let onInactivityDays: (Int) -> Void
    let onMode: (LowSpaceMode) -> Void
    let onMinimum: (String, Int?) -> Void

    /// What is typed. A field starts with the saved value in it, so it reads as editable; its button
    /// is enabled only when the text differs from what is saved and is a whole number.
    @State private var daysText: String?
    @State private var minimumText: [String: String] = [:]

    public init(
        presentation: SettingsPresentation,
        onInactivityDays: @escaping (Int) -> Void = { _ in }, onMode: @escaping (LowSpaceMode) -> Void = { _ in },
        onMinimum: @escaping (String, Int?) -> Void = { _, _ in }
    ) {
        self.presentation = presentation
        self.onInactivityDays = onInactivityDays
        self.onMode = onMode
        self.onMinimum = onMinimum
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            attention
            Divider()
            lowSpace
            Divider()
            inactivity
            Divider()
            section("Paused repositories", presentation.pausedText)
            Divider()
            section("Git shim", presentation.shimText)
            if presentation.isServiceDown {
                Divider()
                section("Tadpole service", ServiceGuidance.start + " " + ServiceGuidance.stop)
            }
        }
        .frame(maxWidth: Self.maxWidth, alignment: .leading)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func section(_ title: String, _ text: String) -> some View {
        UISection(title) { Text(text).uiExplanation().textSelection(.enabled) }
    }

    private var attention: some View {
        UISection(presentation.attention.isEmpty ? "Nothing needs your attention." : "Needs your attention") {
            ForEach(presentation.attention) { a in
                HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                    Image(systemName: "exclamationmark.triangle").foregroundStyle(.orange)
                        .frame(width: UIShape.iconColumn).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                        Text(a.title).font(UIType.font(.body).weight(.medium)).uiWrapping()
                        Text(a.detail).uiExplanation().textSelection(.enabled)
                        if let note = a.note { Text(note).uiExplanation() }
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    /// A number field's button is enabled only when there is something to save: the text is a
    /// whole number and differs from what is saved.
    static func canSave(_ text: String, saved: Int?) -> Bool {
        guard let value = Int(text.trimmingCharacters(in: .whitespaces)) else { return false }
        return value != saved
    }

    // MARK: Inactivity

    private var days: String { daysText ?? String(presentation.inactivityDays) }
    private var daysValue: Int? { Int(days.trimmingCharacters(in: .whitespaces)) }
    private var canSaveDays: Bool { Self.canSave(days, saved: presentation.inactivityDays) }

    private func saveDays() {
        guard canSaveDays, let value = daysValue else { return }
        onInactivityDays(value)
        daysText = nil
    }

    private var inactivity: some View {
        UISection("Inactivity") {
            HStack(spacing: UISpacing.betweenRows) {
                UINumberField("Inactivity days", text: Binding(get: { days }, set: { daysText = $0 }),
                              placeholder: "\(presentation.inactivityDays)", unit: "days", onSubmit: saveDays)
                Button("Save", action: saveDays).disabled(!canSaveDays)
                Spacer(minLength: 0)
            }
            Text(presentation.inactivityText).uiExplanation()
        }
    }

    // MARK: Low free space

    private func minimum(_ v: SettingsPresentation.VolumeRow) -> String {
        minimumText[v.id] ?? v.minimumGB.map(String.init) ?? ""
    }

    private func minimumValue(_ v: SettingsPresentation.VolumeRow) -> Int? {
        Int(minimum(v).trimmingCharacters(in: .whitespaces))
    }

    private func canSetMinimum(_ v: SettingsPresentation.VolumeRow) -> Bool {
        Self.canSave(minimum(v), saved: v.minimumGB)
    }

    private func setMinimum(_ v: SettingsPresentation.VolumeRow) {
        guard canSetMinimum(v), let value = minimumValue(v) else { return }
        onMinimum(v.id, value)
        minimumText[v.id] = nil
    }

    private var lowSpace: some View {
        UISection("Low free space") {
            Picker("When space is low", selection: Binding(get: { presentation.lowSpaceMode }, set: { onMode($0) })) {
                Text("Warn only").tag(LowSpaceMode.warn)
                Text("Decline new worktrees").tag(LowSpaceMode.decline)
            }
            .pickerStyle(.segmented).labelsHidden().accessibilityLabel("When space is low")
            Text(presentation.lowSpaceText).uiExplanation()
            ForEach(presentation.volumes) { v in
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text("\(v.name): \(v.freeText)").font(UIType.font(.body).weight(.medium)).uiPathLine()
                    Text(v.minimumText).font(UIType.font(.callout))
                        .foregroundStyle(v.isBelowMinimum ? Color.orange : Color.secondary).uiWrapping()
                    HStack(spacing: UISpacing.betweenRows) {
                        UINumberField(
                            "Minimum free GB for \(v.name)",
                            text: Binding(get: { minimum(v) }, set: { minimumText[v.id] = $0 }),
                            placeholder: "e.g. 20", unit: "GB", onSubmit: { setMinimum(v) })
                        Button("Set minimum") { setMinimum(v) }.disabled(!canSetMinimum(v))
                        if v.minimumGB != nil {
                            Button("Clear") { onMinimum(v.id, nil); minimumText[v.id] = nil }
                        }
                        Spacer(minLength: 0)
                    }
                }
            }
        }
    }
}
