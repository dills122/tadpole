import SwiftUI
import TadpoleUI

/// The "Set up" part of the Launchers screen: one row per program found, its state in words, and Set Up…, Undo… and
/// Check Again buttons. No logic: the words come from `LaunchersPresentation`, the buttons call `LaunchersModel`.
public struct LaunchersSectionView: View {
    @Bindable var model: LaunchersModel

    public init(model: LaunchersModel) { self.model = model }

    public var body: some View {
        UISection(LauncherStrings.sectionTitle.text) {
            VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
                Text(LauncherStrings.sectionIntro.text).uiExplanation()
                if let problem = model.problem {
                    if model.list == nil {
                        InlineBanner(tone: .caution, message: problem)
                    } else {
                        RefreshFailedBanner(problem)
                    }
                }
                if let presentation = model.presentation {
                    if presentation.rows.isEmpty {
                        Text(LauncherStrings.nothingFound.text).uiExplanation()
                    }
                    ForEach(presentation.rows) { row in
                        LauncherSetupRow(row: row, enabled: !model.isOpen) { model.perform($0, id: row.id) }
                    }
                    if presentation.hiddenCount > 0 || model.showAll {
                        Toggle(LauncherStrings.showAll.text, isOn: $model.showAll)
                            .toggleStyle(.checkbox)
                            .font(UIType.font(.body))
                    }
                    if let line = presentation.notSupportedLine { Text(line).uiExplanation() }
                    if let line = presentation.serviceLine { Text(line).uiExplanation() }
                } else if model.isLoading {
                    LoadingRow(LauncherStrings.loading.text)
                }
            }
        }
        .task { await model.refresh() }
    }
}

/// One program: a symbol that repeats the words, its name, its state, what that means, and its buttons.
struct LauncherSetupRow: View {
    let row: LauncherRowPresentation
    let enabled: Bool
    let perform: (LauncherAction) -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: row.symbol).foregroundStyle(UITextColor.hint)
                .frame(width: UIShape.iconColumn).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                    Text(row.name).font(UIType.font(.body).weight(.medium))
                    Text(row.status).font(UIType.font(.body)).foregroundStyle(UITextColor.content).uiWrapping()
                }
                Text(row.detail).uiExplanation()
                if let note = row.wiredNote { Text(note).uiExplanation() }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: UISpacing.betweenRows)
            ForEach(row.actions, id: \.self) { action in
                Button(action.title) { perform(action) }
                    .buttonStyle(.bordered).controlSize(.small)
                    .disabled(!enabled)
                    .accessibilityLabel(action.accessibilityLabel(row.name))
            }
        }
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
