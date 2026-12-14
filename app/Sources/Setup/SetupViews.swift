import SwiftUI
import TadpoleUI

/// The first-run setup sheet: one screen at a time, in the shared sheet frame. No logic: every sentence comes from
/// `SetupStrings`, every state from `SetupModel`, and the buttons call the model.
public struct SetupSheetView: View {
    let model: SetupModel
    public init(model: SetupModel) { self.model = model }

    public var body: some View {
        UISheet(model.spec, perform: { model.perform($0) }) {
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                if let count = model.stepCount {
                    Text(count).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                }
                if let problem = model.problem {
                    InlineBanner(tone: .critical, message: problem)
                }
                if let shells = model.shells {
                    ShellChecklistView(model: shells)
                } else if model.showsStopWaitingConfirmation {
                    Sentence(SetupWaitWording.confirmation)
                } else if let notice = model.waitingNotice {
                    InlineBanner(tone: .neutral, message: notice)
                } else {
                    switch model.screen {
                    case .welcome: WelcomeScreen(intro: model.welcomeIntro)
                    case .plan: PlanScreen(model: model)
                    case .pathLine:
                        if model.supportsShells {
                            ShellCandidateList(model: model)
                        } else if model.usesLegacyShell {
                            PathLineScreen(model: model)
                        } else {
                            Explanation("This helper uses a different shell plan version. Review the files in Terminal.")
                        }
                    case .questions: QuestionsScreen(model: model)
                    case .repositories: RepositoriesScreen(model: model)
                    case .review: ReviewScreen(model: model)
                    case .working: WorkingScreen(model: model)
                    case .result: ResultScreen(model: model)
                    }
                }
            }
        }
        // The AppKit sheet's zero-height proposal still needs its bounded content height.
        .fixedSize(horizontal: false, vertical: true)
    }
}

// MARK: Parts

private struct Sentence: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading) }
}

private struct Explanation: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).uiExplanation() }
}

/// A path or a line of shell text in the code font. It wraps (a long path is never cut), can be selected, and is
/// one accessibility element.
private struct CodeText: View {
    let text: String
    let label: String?
    init(_ text: String, label: String? = nil) { self.text = text; self.label = label }
    var body: some View {
        Text(text)
            .font(UIType.font(.path))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(UISpacing.scale[1])
            .background(RoundedRectangle(cornerRadius: UIShape.rowRadius).fill(Color.primary.opacity(0.06)))
            .accessibilityLabel(label ?? text)
    }
}

extension SetupRow {
    /// What VoiceOver reads for the step: "title: state", then the fact and the fix the row shows under it. An explicit
    /// label replaces the combined one, so the note and the fix have to be in it (swift-audit A12).
    func spokenLabel(showingNotes: Bool) -> String {
        var parts = [SetupStrings.a11yStepDone.filled(["title": title, "state": SetupPresentation.chip(for: state).words])]
        if showingNotes { parts += [note, fix].compactMap { $0 } }
        return parts.joined(separator: ". ")
    }
}

/// One step: its name and chip, what it does, how to undo it, and any fact or fix the program gave.
private struct StepRow: View {
    /// `full` says everything (the plan and the last look); `progress` is just the name and where it stands;
    /// `result` adds the undo note to a step that now exists, and the fact or fix for one that did not work.
    enum Detail { case full, progress, result }
    let row: SetupRow
    let detail: Detail

    private var showsUndo: Bool {
        switch detail {
        case .full: return true
        case .progress: return false
        case .result: return row.state == .done || row.state == .alreadyDone
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Text(row.title).font(UIType.font(.body).weight(.semibold)).uiWrapping()
                if row.isOptional {
                    Text(SetupStrings.planYouChoose.text).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                }
                Spacer(minLength: UISpacing.betweenRows)
                StatusView(SetupPresentation.chip(for: row.state))
            }
            if detail == .full { Explanation(row.summary) }
            if detail != .progress, let note = row.note { Text(note).font(UIType.font(.callout)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading) }
            if detail != .progress, let fix = row.fix { Text(fix).font(UIType.font(.callout)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading) }
            if showsUndo { Explanation(row.undo) }
        }
        .padding(.vertical, UISpacing.scale[0])
        .accessibilityElement(children: .combine)
        .accessibilityLabel(row.spokenLabel(showingNotes: detail != .progress))
    }
}

private struct StepList: View {
    let rows: [SetupRow]
    var detail: StepRow.Detail = .full
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                if index > 0 { Divider() }
                StepRow(row: row, detail: detail)
            }
        }
    }
}

private struct Loading: View {
    let text: String
    var body: some View {
        HStack(spacing: UISpacing.betweenRows) {
            ProgressView().controlSize(.small)
            Text(text).font(UIType.font(.body)).foregroundStyle(UITextColor.content)
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: Screens

private struct WelcomeScreen: View {
    let intro: String
    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Sentence(intro)
            Sentence(SetupStrings.welcomePromise.text)
            Explanation(SetupStrings.welcomeSafety.text)
        }
    }
}

private struct PlanScreen: View {
    let model: SetupModel
    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Sentence(SetupStrings.planIntro.text)
            Explanation(SetupStrings.planUndoAll.text)
            if model.isBusy { Loading(text: SetupStrings.planLoading.text) }
            StepList(rows: model.planRows)
        }
    }
}

private struct ShellCandidateList: View {
    let model: SetupModel

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Sentence("Each line affects every program that reads the file. You’ll review the files again after setup before anything is added.")
            ForEach(model.shellCandidates) { item in
                VStack(alignment: .leading, spacing: UISpacing.scale[1]) {
                    if item.canChoose, let file = item.file {
                        Toggle("Review \(item.shell) · \(file)", isOn: Binding(
                            get: { model.choices.shellFiles.contains(item.shell) },
                            set: { selected in
                                if selected { model.choices.shellFiles.insert(item.shell) }
                                else { model.choices.shellFiles.remove(item.shell) }
                            }
                        ))
                        .toggleStyle(.checkbox)
                    } else {
                        Sentence(item.shell)
                        if let file = item.file { CodeText(file) }
                    }
                    Explanation(item.detail)
                    if let line = item.line { CodeText(line) }
                }
            }
            Explanation("Leave boxes unchecked to manage files yourself. Uninstall only removes exact lines Tadpole added.")
        }
    }
}

private struct PathLineScreen: View {
    @Bindable var model: SetupModel
    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Sentence(SetupStrings.pathIntro.text)
            switch model.pathLineOffer {
            case .offer(let file, let line):
                Text(SetupStrings.pathFileLabel.text).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                CodeText(file)
                Text(SetupStrings.pathLineLabel.text).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                CodeText(line, label: SetupStrings.a11yPathLine.text)
                Toggle(SetupStrings.pathToggle.filled(["file": file]), isOn: $model.choices.addPathLine)
                    .font(UIType.font(.body))
                if !model.choices.addPathLine { Explanation(SetupStrings.pathOffNote.text) }
                Explanation(SetupStrings.stepPathLineUndo.text)
                Explanation(SetupStrings.pathCaveat.text)
            case .linked(let file, let line):
                Sentence(SetupStrings.pathLinked.filled(["file": file]))
                CodeText(line, label: SetupStrings.a11yPathLine.text)
            case .alreadyThere(let file):
                Sentence(SetupStrings.pathAlready.filled(["file": file]))
            case .unavailable(let line):
                Sentence(SetupStrings.pathUnavailable.text)
                if let line { CodeText(line, label: SetupStrings.a11yPathLine.text) }
            }
        }
    }
}

private struct QuestionsScreen: View {
    @Bindable var model: SetupModel

    private func question(_ title: SetupStrings, _ help: SetupStrings, isOn: Binding<Bool>, enabled: Bool = true) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            Toggle(title.text, isOn: isOn).font(UIType.font(.body)).disabled(!enabled)
            Explanation(help.text).padding(.leading, UISpacing.windowInset)
        }
        .accessibilityElement(children: .contain)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            Sentence(SetupStrings.questionsIntro.text)
            question(.questionServiceNow, .questionServiceNowHelp, isOn: $model.choices.startService)
            question(.questionServiceLogin, .questionServiceLoginHelp, isOn: $model.choices.serviceAtLogin, enabled: model.choices.startService)
            question(.questionAppLogin, .questionAppLoginHelp, isOn: $model.choices.appAtLogin)
            question(.questionSelfTest, .questionSelfTestHelp, isOn: $model.choices.selfTest, enabled: model.choices.startService)
            if !model.choices.startService { Explanation(SetupStrings.questionServiceOffNote.text) }
        }
    }
}

private struct RepositoriesScreen: View {
    let model: SetupModel
    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Sentence(SetupStrings.reposIntro.text)
            if model.choices.repositories.isEmpty {
                Explanation(SetupStrings.reposNone.text)
            } else {
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    ForEach(model.choices.repositories, id: \.self) { path in
                        HStack(spacing: UISpacing.betweenRows) {
                            Image(systemName: "folder").foregroundStyle(UITextColor.hint).accessibilityHidden(true)
                            Text(path).font(UIType.font(.path)).uiPathLine().help(path).frame(maxWidth: .infinity, alignment: .leading)
                            Button(SetupStrings.buttonTakeOff.text) { model.remove(repository: path) }
                                .accessibilityLabel(SetupStrings.a11yTakeOff.filled(["path": path]))
                        }
                    }
                }
                .accessibilityLabel(SetupStrings.reposListLabel.text)
            }
            Button(SetupStrings.buttonAddFolder.text) { model.addFolders() }
            Explanation(SetupStrings.reposUndo.text)
        }
    }
}

private struct ReviewScreen: View {
    let model: SetupModel
    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            Sentence(SetupStrings.reviewIntro.text)
            if model.isBusy { Loading(text: SetupStrings.reviewLoading.text) }
            if !model.repositoryLooks.isEmpty {
                UISection(SetupStrings.reviewRepositoriesTitle.text) {
                    ForEach(model.repositoryLooks, id: \.path) { look in
                        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                            CodeText(look.path)
                            ForEach(look.lines, id: \.self) { Text($0).font(UIType.font(.callout)).uiWrapping() }
                        }
                    }
                    Explanation(SetupStrings.reviewRepositoriesNote.text)
                }
            }
            if !model.proposedFiles.isEmpty {
                UISection("Separate shell review after setup") {
                    ForEach(model.proposedFiles) { item in
                        if let file = item.file { CodeText(file) }
                    }
                }
            }
            StepList(rows: model.reviewRows)
        }
    }
}

private struct WorkingScreen: View {
    let model: SetupModel
    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            Loading(text: SetupStrings.a11yWorking.text)
            Sentence(SetupStrings.workingNote.text)
            StepList(rows: model.runningRows, detail: .progress)
        }
    }
}

private struct ResultScreen: View {
    let model: SetupModel

    private func steps(_ summary: SetupSummary) -> some View {
        UISection(SetupStrings.stepsTitle.text) { StepList(rows: model.resultRows, detail: .result) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let summary = model.summary {
                InlineBanner(tone: summary.needsAttention ? .caution : .good, message: summary.body)
                if model.supportsShells && !summary.needsAttention {
                    Explanation("Your shell choices still need confirmation. Open new windows after making changes.")
                    Button("Review shells…") { Task { await model.reviewShells() } }
                }
                // When something did not work the steps come first: they say what and how to fix it. After a good run
                // what to do next comes first and the steps are the record underneath.
                if summary.needsAttention { steps(summary) }
                if !summary.whatNow.isEmpty {
                    UISection(SetupStrings.whatNowTitle.text) {
                        ForEach(summary.whatNow, id: \.self) { line in
                            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                                Text("•").accessibilityHidden(true)
                                Text(line).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                    }
                }
                if model.usesLegacyShell, !model.pathLineAdded, let line = model.pathLineOffer.line {
                    UISection(SetupStrings.leftOutLineTitle.text) {
                        Explanation(SetupStrings.leftOutLineBody.text)
                        CodeText(line, label: SetupStrings.a11yPathLine.text)
                        HStack {
                            Button(SetupStrings.buttonCopyLine.text) { model.copyPathLine() }
                            if let notice = model.copyNotice { Text(notice).font(UIType.font(.callout)).foregroundStyle(UITextColor.content) }
                        }
                    }
                }
                if let text = summary.doctorText {
                    UISection(SetupStrings.doctorTitle.text) {
                        if let note = summary.doctorNote { Sentence(note) }
                        CodeText(text)
                    }
                }
                if !summary.needsAttention { steps(summary) }
                Explanation(SetupStrings.undoFooter.text)
            }
        }
    }
}


/// The banner above the window's screens while an update waits to be finished.
public struct FinishUpdatingBanner: View {
    let model: SetupModel
    /// Its button. The window passes its own request, which is refused while another sheet is up (#670).
    let open: @MainActor () -> Void
    public init(model: SetupModel, open: (@MainActor () -> Void)? = nil) {
        self.model = model
        self.open = open ?? { model.openFinishGuide() }
    }

    public var body: some View {
        InlineBanner(
            tone: .accent, message: SetupStrings.updateBannerMessage.text,
            actionTitle: SetupStrings.updateBannerButton.text, action: { open() })
    }
}

/// The guide: what finishing an update does, and the one line to run in Terminal.
public struct FinishUpdatingSheetView: View {
    let model: SetupModel
    public init(model: SetupModel) { self.model = model }

    public var body: some View {
        UISheet(model.finishGuideSpec, width: 520, perform: { model.performFinishGuide($0) }) {
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                Sentence(SetupStrings.finishGuideIntro.text)
                Sentence(SetupStrings.finishGuideStep.text)
                if let command = model.updateCommand { CodeText(command, label: SetupStrings.a11yCommand.text) }
                if let notice = model.copyNotice { Text(notice).font(UIType.font(.callout)).foregroundStyle(UITextColor.content) }
                Explanation(SetupStrings.finishGuideAsks.text)
                Explanation(SetupStrings.finishGuideBack.text)
            }
        }
    }
}
