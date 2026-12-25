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
    /// Today's page, or Settings B's four groups behind their switch (#1000).
    let layout: SettingsLayout

    public init(
        model: SettingsModel, onResume: @escaping (String) -> Void = { _ in }, onAbout: (() -> Void)? = nil,
        updates: UpdatesModel? = nil, info: AboutModel? = nil, layout: SettingsLayout = .saved()
    ) {
        self.model = model
        self.onResume = onResume
        self.onAbout = onAbout
        self.updates = updates
        self.info = info
        self.layout = layout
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
            // Everyday controls first (the service being down is said at their top, never folded) (owner decision 2026-12-15): start at login, idle days, the update check.
            if model.hasLoaded {
                controls
            } else {
                if model.loadError == nil { LoadingRow("Loading settings") }
                // This local action remains available before the service answers.
                if let info { LoginItemsButton(info: info) }
            }
            // Updates and Help and information need no service: shown even while it is down and the form could not load.
            if let updates {
                updatesSection(updates).frame(maxWidth: .infinity, alignment: .leading)
            }
            Divider()
            // The rest, each folded behind one line that says its current value.
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                if model.hasLoaded {
                    SettingsFoldedSections(
                        presentation: model.presentation, saved: model.saved, isSaving: model.isSaving,
                        isOpen: { model.isOpen($0) }, setOpen: { model.setOpen($0, $1) }, onResume: onResume,
                        onMinimum: { setMinimum($0, $1) }, sections: layout.foldedSections)
                }
                if let updates, layout.foldedSections.contains(.updateNote) {
                    SettingsFold(.updateNote, summary: nil, marker: nil, isExpanded: open(.updateNote)) {
                        UpdateNoteView(model: updates)
                    }
                }
                if let info {
                    SettingsFold(.help, summary: model.presentation.summary(.help), marker: nil, isExpanded: open(.help)) {
                        HelpInfoSectionView(presentation: info.helpInfo, open: { info.openLink(id: $0) }, showsHeading: false)
                    }
                }
            }
            // About is always reachable, even while the service is down and the form could not load.
            if let onAbout {
                Button(AboutStrings.settingsButton.text, action: onAbout)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .updatedAt(model.lastUpdated)
    }

    @ViewBuilder private var controls: some View {
        switch layout {
        case .folds:
            SettingsEverydayView(
                presentation: model.presentation, saved: model.saved, isSaving: model.isSaving,
                onStartAtLogin: { setStartAtLogin($0) }, onInactivityDays: { setInactivityDays($0) }, info: info)
        case .groups:
            SettingsGroupsView(
                presentation: model.presentation, saved: model.saved, isSaving: model.isSaving,
                onStartAtLogin: { setStartAtLogin($0) }, onInactivityDays: { setInactivityDays($0) },
                onMinimum: { setMinimum($0, $1) }, info: info)
        }
    }

    @ViewBuilder private func updatesSection(_ updates: UpdatesModel) -> some View {
        switch layout {
        case .folds: UpdatesSectionView(model: updates)
        // The Updates group: its own heading, and the full note where today's page folds it.
        case .groups:
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                Divider()
                UpdatesSectionView(model: updates, foldsNote: false)
            }
        }
    }

    private func setStartAtLogin(_ on: Bool) { Task { await model.setStartAtLogin(on) } }
    private func setInactivityDays(_ days: Int) { Task { await model.setInactivityDays(days) } }
    private func setMinimum(_ volumeId: String, _ gigabytes: Int?) {
        Task { await model.setMinimum(volumeId: volumeId, gigabytes: gigabytes) }
    }

    private func open(_ section: SettingsSection) -> Binding<Bool> {
        Binding(get: { model.isOpen(section) }, set: { model.setOpen(section, $0) })
    }
}

/// One folded section (owner decision 2026-12-15): its title, what it holds now in a few words, and a marker chip when
/// something in it needs a look (never colour alone). Its content is inline, so its buttons and fields work with the
/// keyboard and VoiceOver and its words can be selected.
public struct SettingsFold<Content: View>: View {
    let section: SettingsSection
    let summary: String?
    let marker: String?
    let isExpanded: Binding<Bool>
    let content: Content

    public init(
        _ section: SettingsSection, summary: String?, marker: String?, isExpanded: Binding<Bool>, @ViewBuilder content: () -> Content
    ) {
        self.section = section
        self.summary = summary
        self.marker = marker
        self.isExpanded = isExpanded
        self.content = content()
    }

    public var body: some View {
        DisclosureGroup(isExpanded: isExpanded) {
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) { content }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, UISpacing.scale[0])
        } label: {
            // The title and a marker keep their size; the value (names and paths) takes what is left of the column, cut in
            // the middle when it is longer (many paused repositories, long volume names). The whole value is in its help and inside.
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Text(section.title).font(UIType.font(.body).weight(.medium)).fixedSize()
                if let marker {
                    StatusChip(StatusDescriptor(marker, symbol: "exclamationmark.triangle", tone: .caution, style: .chip)).fixedSize()
                }
                if let summary {
                    Text(summary).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                        .uiPathLine().help(summary)
                }
                Spacer(minLength: 0)
            }
            .accessibilityElement(children: .combine)
        }
    }
}

/// A "?" beside a control: its longer explanation, which carries no button (the disclosure rule, 2026-12-15).
struct SettingsHelpButton: View {
    let label: String
    let text: String
    @State private var shows = false

    var body: some View {
        Button { shows.toggle() } label: {
            Image(systemName: "questionmark.circle").foregroundStyle(UITextColor.hint)
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(label)
        .help(text)
        .popover(isPresented: $shows, arrowEdge: .bottom) {
            Text(text).uiExplanation().textSelection(.enabled)
                .padding(UISpacing.scale[3])
                .frame(width: 320, alignment: .leading)
        }
    }
}

/// The pure content, so a render test needs no model or daemon: the everyday controls, then the folded sections.
public struct SettingsContentView: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    /// A change is on its way to the service. The stepper waits: a click made now would be dropped.
    let isSaving: Bool
    let isOpen: (SettingsSection) -> Bool
    let setOpen: (SettingsSection, Bool) -> Void
    let onResume: (String) -> Void
    let onStartAtLogin: (Bool) -> Void
    let onInactivityDays: (Int) -> Void
    let onMode: (LowSpaceMode) -> Void
    let onMinimum: (String, Int?) -> Void

    public init(
        presentation: SettingsPresentation, saved: SettingsField? = nil, isSaving: Bool = false,
        isOpen: @escaping (SettingsSection) -> Bool = { _ in false }, setOpen: @escaping (SettingsSection, Bool) -> Void = { _, _ in },
        onResume: @escaping (String) -> Void = { _ in }, onStartAtLogin: @escaping (Bool) -> Void = { _ in },
        onInactivityDays: @escaping (Int) -> Void = { _ in }, onMode: @escaping (LowSpaceMode) -> Void = { _ in },
        onMinimum: @escaping (String, Int?) -> Void = { _, _ in }
    ) {
        self.presentation = presentation
        self.saved = saved
        self.isSaving = isSaving
        self.isOpen = isOpen
        self.setOpen = setOpen
        self.onResume = onResume
        self.onStartAtLogin = onStartAtLogin
        self.onInactivityDays = onInactivityDays
        self.onMode = onMode
        self.onMinimum = onMinimum
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            SettingsEverydayView(
                presentation: presentation, saved: saved, isSaving: isSaving, onStartAtLogin: onStartAtLogin,
                onInactivityDays: onInactivityDays)
            Divider()
            SettingsFoldedSections(
                presentation: presentation, saved: saved, isSaving: isSaving, isOpen: isOpen, setOpen: setOpen,
                onResume: onResume, onMinimum: onMinimum)
        }
        // No width of its own: the form fills the page's column like every other screen (FIX-PAGE-WIDTH).
        .frame(maxWidth: .infinity, alignment: .leading)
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
        !isSaving && canSave(text, saved: saved) && minimumProblem(text, savedText: nil) == nil
    }

    /// Why the typed minimum cannot be saved, or nil. The saved text itself is never judged.
    static func minimumProblem(_ text: String, savedText: String?) -> String? {
        let typed = text.trimmingCharacters(in: .whitespaces)
        guard !typed.isEmpty, typed != savedText else { return nil }
        let tooLarge = "That number is too large."
        let largest = Int.max / SettingsPresentation.bytesPerGB
        if let value = Int(typed), value >= 1 { return value > largest ? tooLarge : nil }
        // Digits that do not fit a number at all are still a whole number, only too large.
        if Int(typed) == nil, typed.allSatisfy({ $0.isASCII && $0.isNumber }) { return tooLarge }
        return "Enter a whole number of GB, 1 or more."
    }

    /// Clear waits for a running save for the same reason.
    static func canClearMinimum(isSaving: Bool) -> Bool { !isSaving }

    /// What the minimum field holds: what the person typed, else the saved value exactly (a minimum set from the command
    /// line can be 1.6 GB; showing 2 would offer a value that cannot be saved over it).
    static func fieldText(_ v: SettingsPresentation.VolumeRow, edited: String?) -> String {
        edited ?? v.minimumFieldText ?? ""
    }
}

/// "Saved" beside the control the service last accepted a change for.
struct SavedMark: View {
    let saved: SettingsField?
    let field: SettingsField

    var body: some View {
        if saved == field {
            UIToneLabel("Saved", symbol: "checkmark", tone: .good, font: UIType.font(.subheadline))
        }
    }
}

/// The controls people change: start at login and the idle days, each with one short line (owner decision 2026-12-15).
/// The service being down is said above them, never folded.
public struct SettingsEverydayView: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    let isSaving: Bool
    let onStartAtLogin: (Bool) -> Void
    let onInactivityDays: (Int) -> Void
    let info: AboutModel?

    public init(
        presentation: SettingsPresentation, saved: SettingsField?, isSaving: Bool, onStartAtLogin: @escaping (Bool) -> Void,
        onInactivityDays: @escaping (Int) -> Void, info: AboutModel? = nil
    ) {
        self.presentation = presentation
        self.saved = saved
        self.isSaving = isSaving
        self.onStartAtLogin = onStartAtLogin
        self.onInactivityDays = onInactivityDays
        self.info = info
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if presentation.isServiceDown { ServiceDownBanner() }
            StartAtLoginControls(presentation: presentation, saved: saved, onStartAtLogin: onStartAtLogin, info: info)
            cleanup
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var cleanup: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            if let days = presentation.inactivityDays {
                HStack(spacing: UISpacing.betweenRows) {
                    Stepper(
                        "Flag a worktree as idle after \(days) day\(days == 1 ? "" : "s")",
                        value: Binding(get: { days }, set: { onInactivityDays($0) }), in: SettingsPresentation.inactivityDaysRange)
                        .disabled(isSaving)
                    SavedMark(saved: saved, field: .inactivityDays)
                    Spacer(minLength: 0)
                }
                Text(SettingsPresentation.idleNeverRemoves).uiExplanation()
            } else {
                Text("Waiting for the Tadpole service to say how many days.").uiExplanation()
            }
        }
    }
}

/// The service being down, said above the controls and never folded.
struct ServiceDownBanner: View {
    var body: some View {
        InlineBanner(tone: .caution, message: ServiceGuidance.start + " " + ServiceGuidance.stop)
    }
}

/// Start at login: the switch, its one line, the longer words behind "?", and the way to Login Items.
struct StartAtLoginControls: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    let onStartAtLogin: (Bool) -> Void
    let info: AboutModel?

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(spacing: UISpacing.betweenRows) {
                Toggle(
                    "Start Tadpole at login",
                    isOn: Binding(get: { presentation.startup.isOn }, set: { onStartAtLogin($0) }))
                    .toggleStyle(.switch)
                    .disabled(!presentation.startup.canChange)
                SavedMark(saved: saved, field: .startAtLogin)
                if presentation.startup.shortText != presentation.startup.text {
                    SettingsHelpButton(label: "About start at login", text: presentation.startup.text)
                }
                Spacer(minLength: 0)
            }
            Text(presentation.startup.shortText).uiExplanation()
            if let info { LoginItemsButton(info: info) }
        }
    }
}

struct LoginItemsButton: View {
    let info: AboutModel

    func open() { info.openLoginItemsSettings() }

    var body: some View {
        Button("Open Login Items Settings", action: open)
    }
}

/// What is changed rarely, each folded behind one line that says its current value (owner decision 2026-12-15). A
/// section that needs a look (a volume below its minimum, the shim not first or missing) carries a marker and opens
/// itself until the person folds it.
public struct SettingsFoldedSections: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    let isSaving: Bool
    let isOpen: (SettingsSection) -> Bool
    let setOpen: (SettingsSection, Bool) -> Void
    let onResume: (String) -> Void
    let onMinimum: (String, Int?) -> Void

    /// The folds drawn here; the groups show the others in full.
    let sections: [SettingsSection]

    /// What is typed in a minimum field, held here so folding a section does not lose it.
    @State private var minimumText: [String: String] = [:]

    public init(
        presentation: SettingsPresentation, saved: SettingsField?, isSaving: Bool, isOpen: @escaping (SettingsSection) -> Bool,
        setOpen: @escaping (SettingsSection, Bool) -> Void, onResume: @escaping (String) -> Void,
        onMinimum: @escaping (String, Int?) -> Void, minimumText: [String: String] = [:],
        sections: [SettingsSection] = SettingsSection.allCases
    ) {
        self.sections = sections
        self._minimumText = State(initialValue: minimumText)
        self.presentation = presentation
        self.saved = saved
        self.isSaving = isSaving
        self.isOpen = isOpen
        self.setOpen = setOpen
        self.onResume = onResume
        self.onMinimum = onMinimum
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            if sections.contains(.lowSpace) {
                fold(.lowSpace) {
                    LowSpaceRows(
                        presentation: presentation, saved: saved, isSaving: isSaving, text: $minimumText,
                        onMinimum: onMinimum)
                }
            }
            if sections.contains(.paused) { fold(.paused) { paused } }
            if sections.contains(.cleanup), presentation.inactivityDays != nil {
                fold(.cleanup) { Text(presentation.inactivityText).uiExplanation().textSelection(.enabled) }
            }
            if sections.contains(.shim) {
                fold(.shim) { Text(presentation.shimText).uiExplanation().textSelection(.enabled) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func fold<C: View>(_ section: SettingsSection, @ViewBuilder _ content: () -> C) -> some View {
        SettingsFold(
            section, summary: presentation.summary(section), marker: presentation.marker(section),
            isExpanded: Binding(get: { isOpen(section) }, set: { setOpen(section, $0) }), content: content)
    }

    // MARK: Paused repositories

    @ViewBuilder private var paused: some View {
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

/// The low-space words and, for each volume, its minimum: Set, Clear, "Saved" and why a number cannot be saved. The typed
/// text is the caller's, so it outlives a folded section.
struct LowSpaceRows: View {
    let presentation: SettingsPresentation
    let saved: SettingsField?
    let isSaving: Bool
    @Binding var text: [String: String]
    let onMinimum: (String, Int?) -> Void

    private func minimum(_ v: SettingsPresentation.VolumeRow) -> String {
        SettingsContentView.fieldText(v, edited: text[v.id])
    }

    private func minimumValue(_ v: SettingsPresentation.VolumeRow) -> Int? {
        Int(minimum(v).trimmingCharacters(in: .whitespaces))
    }

    private func canSetMinimum(_ v: SettingsPresentation.VolumeRow) -> Bool {
        SettingsContentView.canSetMinimum(minimum(v), saved: v.minimumGB, isSaving: isSaving)
    }

    private func problem(_ v: SettingsPresentation.VolumeRow) -> String? {
        SettingsContentView.minimumProblem(minimum(v), savedText: v.minimumFieldText)
    }

    private func setMinimum(_ v: SettingsPresentation.VolumeRow) {
        // Return on text that cannot be saved: the text stays, and the reason under the field is read out.
        if let why = problem(v) { AccessibilityNotification.Announcement(why).post() }
        guard canSetMinimum(v), let value = minimumValue(v) else { return }
        onMinimum(v.id, value)
        text[v.id] = nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            // No mode picker: its decline choice promised protection nothing gives yet (issue #371). The stored
            // setting and `onMode` stay, so the choice returns when the shim enforces it.
            Text(presentation.lowSpaceText).uiExplanation()
            ForEach(presentation.volumes) { v in
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text("\(v.name): \(v.freeText)").font(UIType.font(.body).weight(.medium)).uiPathLine()
                    // In words: the symbol alone is not read by VoiceOver.
                    if v.isBelowMinimum {
                        UIToneLabel(
                            SettingsPresentation.belowMinimumWords, symbol: "exclamationmark.triangle", tone: .caution
                        ).uiWrapping()
                    }
                    Text(v.minimumText).uiExplanation()
                    HStack(spacing: UISpacing.betweenRows) {
                        UINumberField(
                            "Minimum free GB for \(v.name)",
                            text: Binding(get: { minimum(v) }, set: { text[v.id] = $0 }),
                            placeholder: "e.g. 20", unit: "GB", onSubmit: { setMinimum(v) })
                            .accessibilityHint(problem(v) ?? "")
                        Button("Set minimum") { setMinimum(v) }.disabled(!canSetMinimum(v))
                            .accessibilityLabel(v.setMinimumLabel)
                        if v.hasMinimum {
                            Button("Clear") {
                                guard SettingsContentView.canClearMinimum(isSaving: isSaving) else { return }
                                onMinimum(v.id, nil)
                                text[v.id] = nil
                            }
                            .disabled(!SettingsContentView.canClearMinimum(isSaving: isSaving))
                            .accessibilityLabel(v.clearMinimumLabel)
                        }
                        if minimum(v).trimmingCharacters(in: .whitespaces) == (v.minimumFieldText ?? "") {
                            SavedMark(saved: saved, field: .minimum(volumeId: v.id))
                        }
                        Spacer(minLength: 0)
                    }
                    if let why = problem(v) {
                        UIToneLabel(why, symbol: "exclamationmark.triangle", tone: .caution).uiWrapping()
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(v.name)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
