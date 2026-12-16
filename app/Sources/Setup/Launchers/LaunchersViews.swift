import SwiftUI
import TadpoleUI

/// The Launchers page's one list (owner decision 2026-12-15): one row per program with its state, what the service saw,
/// one short line and at most one button; everything else under the row's "Details" disclosure. Programs that cannot be
/// set up from here are folded under "Other programs". No logic: the words come from `LauncherPagePresentation`, the
/// buttons and the open disclosures live in `LaunchersModel`.
public struct LaunchersSectionView: View {
    @Bindable var model: LaunchersModel
    /// What the service saw, per program (the app maps it from the coverage explanation).
    let seen: [LauncherSeen]
    /// More sentences for the page's "?" popover, after the section's own (the coverage purpose, from the app).
    let about: [String]

    public init(model: LaunchersModel, seen: [LauncherSeen] = [], about: [String] = []) {
        self.model = model
        self.seen = seen
        self.about = about
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Text(LauncherStrings.sectionTitle.text).font(UIType.font(.headline)).accessibilityAddTraits(.isHeader)
                AboutPopoverButton(lines: [LauncherStrings.sectionIntro.text] + about)
                Spacer(minLength: 0)
            }
            if let problem = model.problem {
                if model.list == nil {
                    InlineBanner(tone: .caution, message: problem)
                } else {
                    RefreshFailedBanner(problem)
                }
            }
            if let page = model.page(seen: seen) {
                // Safety: the service being down is said above the list, never folded.
                if let line = page.serviceLine { InlineBanner(tone: .caution, message: line) }
                if page.rows.isEmpty {
                    Text(LauncherStrings.nothingFound.text).uiExplanation()
                }
                ForEach(page.rows) { row in
                    LauncherPageRowView(row: row, enabled: !model.isOpen, isExpanded: disclosure(row.id)) {
                        model.perform($0, id: row.id)
                    }
                }
                if !page.others.isEmpty {
                    DisclosureGroup(isExpanded: disclosure(LauncherPagePresentation.othersDisclosure)) {
                        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                            ForEach(page.others) { line in
                                LauncherOtherLineView(line: line, enabled: !model.isOpen) { model.perform($0, id: line.id) }
                            }
                        }
                        .padding(.top, UISpacing.scale[0])
                    } label: {
                        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                            Text(LauncherStrings.othersTitle.text).font(UIType.font(.body).weight(.medium))
                            Text(page.othersSummary).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                            // A warning folded here is marked on the folded line (never colour alone).
                            if let notes = page.othersNotesTitle {
                                UIToneLabel(notes, symbol: "exclamationmark.triangle", tone: .caution, font: UIType.font(.subheadline))
                            }
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            } else if model.isLoading {
                LoadingRow(LauncherStrings.loading.text)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Every disclosure starts folded each time the page is opened (`AppModel.navigate(to:)` folds them).
        .task { await model.refresh() }
    }

    private func disclosure(_ id: String) -> Binding<Bool> {
        Binding(get: { model.detailsOpen(id) }, set: { model.setDetails(id, open: $0) })
    }
}

/// One program under "Other programs": its name and what it is, the record of a set up Tadpole made for it, and Undo…
/// when there is one (it still opens the same dry-run sheet).
struct LauncherOtherLineView: View {
    let line: LauncherOtherLine
    let enabled: Bool
    let perform: (LauncherAction) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.scale[0]) {
                if line.warns {
                    Image(systemName: "exclamationmark.triangle").foregroundStyle(StatusTone.caution.color).accessibilityHidden(true)
                }
                Text("\(line.name): \(line.text)").uiExplanation().textSelection(.enabled)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            ForEach(Array(line.details.enumerated()), id: \.offset) { _, sentence in
                Text(sentence).uiExplanation().textSelection(.enabled)
            }
            if !line.actions.isEmpty {
                HStack(spacing: UISpacing.betweenRows) {
                    ForEach(line.actions, id: \.self) { action in
                        Button(action.title) { perform(action) }
                            .buttonStyle(.bordered).controlSize(.small)
                            .disabled(!enabled)
                            .accessibilityLabel(action.accessibilityLabel(line.name))
                    }
                }
            }
        }
    }
}

/// A "?" beside a heading: the page's explanations, which carry no button (the owner's disclosure rule, 2026-12-15).
struct AboutPopoverButton: View {
    let lines: [String]
    @State private var shows = false

    var body: some View {
        Button { shows.toggle() } label: {
            Image(systemName: "questionmark.circle").foregroundStyle(UITextColor.hint)
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(LauncherStrings.aboutPage.text)
        .help(LauncherStrings.aboutPage.text)
        .popover(isPresented: $shows, arrowEdge: .bottom) {
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                ForEach(lines, id: \.self) { Text($0).uiExplanation().textSelection(.enabled) }
            }
            .padding(UISpacing.scale[3])
            .frame(width: 360)
        }
    }
}

/// One program: a symbol that repeats its state, the name, the state (a chip only when it needs a step), what the service
/// saw, one short line, the one button, and the folded "Details" with every other sentence and button.
struct LauncherPageRowView: View {
    let row: LauncherPageRow
    let enabled: Bool
    let isExpanded: Binding<Bool>
    let perform: (LauncherAction) -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: row.status.symbol ?? "circle").foregroundStyle(row.status.tone.color)
                .frame(width: UIShape.iconColumn).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    UIFlowLayout {
                        Text(row.name).font(UIType.font(.body).weight(.medium))
                        StatusView(StatusDescriptor(row.status.words, tone: row.status.tone, style: row.status.style))
                        if let seen = row.seen { StatusView(seen) }
                    }
                    Text(row.line).uiExplanation()
                }
                .accessibilityElement(children: .combine)
                if row.hasDetails {
                    DisclosureGroup(isExpanded: isExpanded) {
                        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                            ForEach(Array(row.details.enumerated()), id: \.offset) { _, sentence in
                                Text(sentence).uiExplanation().textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            if !row.detailActions.isEmpty {
                                HStack(spacing: UISpacing.betweenRows) {
                                    ForEach(row.detailActions, id: \.self) { action in
                                        button(action)
                                    }
                                }
                                .padding(.top, UISpacing.scale[0])
                            }
                        }
                        .padding(.top, UISpacing.scale[0])
                    } label: {
                        detailsLabel
                    }
                    .accessibilityLabel(LauncherStrings.labelDetails.filled(["name": row.name]))
                }
            }
            Spacer(minLength: UISpacing.betweenRows)
            if let primary = row.primary { button(primary) }
        }
    }

    /// "Details", or "Details · 1 note" with a warning symbol when a folded sentence is a warning (never colour alone).
    @ViewBuilder private var detailsLabel: some View {
        if row.notes > 0 {
            UIToneLabel(row.detailsTitle, symbol: "exclamationmark.triangle", tone: .caution, font: UIType.font(.subheadline))
        } else {
            Text(row.detailsTitle).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
        }
    }

    private func button(_ action: LauncherAction) -> some View {
        Button(action.title) { perform(action) }
            .buttonStyle(.bordered).controlSize(.small)
            .disabled(!enabled)
            .accessibilityLabel(action.accessibilityLabel(row.name))
    }
}

/// The Set Up and Undo sheet: what will change (from a dry run), then what happened. Cancel is the way out, Escape
/// reaches it, and Return never confirms (docs/design/launcher-setup.md 7).
public struct LauncherSheetView: View {
    let model: LaunchersModel
    public init(model: LaunchersModel) { self.model = model }

    public var body: some View {
        if let sheet = model.sheet, let shells = model.shells {
            UISheet(shells.spec(title: sheet.title), perform: { model.sheetPerform($0) }) {
                ShellChecklistView(model: shells)
            }
        } else if let sheet = model.sheet {
            UISheet(sheet.spec, perform: { model.sheetPerform($0) }) {
                VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                    switch sheet.phase {
                    case .loading:
                        LoadingRow(LauncherStrings.sheetLoading.text)
                    case .working:
                        LoadingRow(LauncherStrings.sheetWorking.text)
                    case .preview(let change), .result(let change):
                        ChangeBody(text: LauncherChangeText.make(change, name: sheet.name))
                        if let problem = model.sheetCheckProblem {
                            InlineBanner(tone: .caution, message: problem)
                        } else if case .result = sheet.phase, model.sheetChecked, let row = model.sheetRow {
                            Text(LauncherStrings.checkedAgain.filled(["name": row.name, "status": row.status, "detail": row.detail]))
                                .font(UIType.font(.body)).uiWrapping()
                        }
                    case .problem(let words):
                        InlineBanner(tone: .critical, message: words)
                    }
                }
            }
        }
    }
}

private struct ChangeBody: View {
    let text: LauncherChangeText

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
            if let heading = text.heading {
                Text(heading).font(UIType.font(.body).weight(.medium))
            }
            ForEach(text.steps) { step in
                HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                    Text(step.word).font(UIType.font(.callout).weight(.medium)).frame(minWidth: 90, alignment: .leading)
                    Text(step.text).font(UIType.font(.body)).uiWrapping()
                }
                .accessibilityElement(children: .combine)
            }
            if let line = text.line {
                Text("\(LauncherStrings.sheetLine.text) \(line.file)").uiExplanation()
                Text(line.text)
                    .font(UIType.font(.path))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(UISpacing.scale[1])
                    .background(RoundedRectangle(cornerRadius: UIShape.rowRadius).fill(Color.primary.opacity(0.06)))
            }
            ForEach(Array(text.notes.enumerated()), id: \.offset) { _, note in
                Text(note).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
            }
            if !text.tail.isEmpty {
                Text(text.tail).font(UIType.font(.body).weight(.medium)).uiWrapping()
            }
        }
    }
}
