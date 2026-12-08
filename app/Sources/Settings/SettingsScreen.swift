import SwiftUI
import TreepoolClient

/// Settings and attention. Attention comes first: those are the things to act on.
public struct SettingsScreen: View {
    let model: SettingsModel

    public init(model: SettingsModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let e = model.loadError {
                Label(e, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange)
            }
            if let e = model.changeError {
                Label(e, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange)
            }
            if model.hasLoaded {
                SettingsContentView(
                    presentation: model.presentation,
                    onInactivityDays: { d in Task { await model.setInactivityDays(d) } },
                    onMode: { m in Task { await model.setLowSpaceMode(m) } },
                    onMinimum: { id, g in Task { await model.setMinimum(volumeId: id, gigabytes: g) } })
            } else if model.loadError == nil {
                Text("Loading settings").foregroundStyle(.secondary)
            }
        }
    }
}

/// The pure content, so a render test needs no model or daemon.
public struct SettingsContentView: View {
    let presentation: SettingsPresentation
    let onInactivityDays: (Int) -> Void
    let onMode: (LowSpaceMode) -> Void
    let onMinimum: (String, Int?) -> Void

    @State private var daysText = ""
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
        VStack(alignment: .leading, spacing: 12) {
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
    }

    private func section(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.body.weight(.medium))
            Text(text).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
        }
    }

    private var attention: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(presentation.attention.isEmpty ? "Nothing needs your attention." : "Needs your attention")
                .font(.body.weight(.medium))
            ForEach(presentation.attention) { a in
                VStack(alignment: .leading, spacing: 1) {
                    Label(a.title, systemImage: "exclamationmark.triangle").font(.caption.weight(.medium)).foregroundStyle(.orange)
                    Text(a.detail).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                }
            }
        }
    }

    private var inactivity: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Inactivity").font(.body.weight(.medium))
            HStack {
                TextField("Days", text: $daysText, prompt: Text("\(presentation.inactivityDays)"))
                    .frame(width: 60).accessibilityLabel("Inactivity days")
                Button("Save") {
                    onInactivityDays(Int(daysText.trimmingCharacters(in: .whitespaces)) ?? 0)
                    daysText = ""
                }.disabled(daysText.isEmpty)
            }
            Text(presentation.inactivityText).font(.caption).foregroundStyle(.secondary)
        }
    }

    private var lowSpace: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Low free space").font(.body.weight(.medium))
            Picker("When space is low", selection: Binding(get: { presentation.lowSpaceMode }, set: { onMode($0) })) {
                Text("Warn only").tag(LowSpaceMode.warn)
                Text("Decline new worktrees").tag(LowSpaceMode.decline)
            }
            .pickerStyle(.segmented).labelsHidden().accessibilityLabel("When space is low")
            Text(presentation.lowSpaceText).font(.caption).foregroundStyle(.secondary)
            ForEach(presentation.volumes) { v in
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(v.name): \(v.freeText)").font(.caption.weight(.medium))
                    Text(v.minimumText).font(.caption).foregroundStyle(v.isBelowMinimum ? Color.orange : Color.secondary)
                    HStack {
                        TextField("GB", text: Binding(get: { minimumText[v.id, default: ""] }, set: { minimumText[v.id] = $0 }),
                                  prompt: Text(v.minimumGB.map(String.init) ?? "GB"))
                            .frame(width: 60).accessibilityLabel("Minimum free GB for \(v.name)")
                        Button("Set minimum") {
                            onMinimum(v.id, Int(minimumText[v.id, default: ""].trimmingCharacters(in: .whitespaces)) ?? 0)
                            minimumText[v.id] = ""
                        }.disabled(minimumText[v.id, default: ""].isEmpty)
                        if v.minimumGB != nil { Button("Clear") { onMinimum(v.id, nil) } }
                    }
                }
            }
        }
    }
}
