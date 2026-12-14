import SwiftUI
import TadpoleUI

extension ShellChecklist {
    func spec(title: String) -> SheetSpec {
        let cancel = SheetButtonSpec("cancel", "Cancel", .cancel, enabled: phase != .applying)
        let again = SheetButtonSpec("shellAgain", "Review shells", .secondary, leading: true)
        var buttons = [cancel]
        switch phase {
        case .loading, .applying: break
        case .choosing:
            buttons.append(SheetButtonSpec("shellReview", "Review changes", .primary, enabled: !selected.isEmpty))
        case .reviewing:
            buttons.insert(again, at: 0)
            buttons.append(SheetButtonSpec("shellApply", undo ? "Undo selected" : "Apply changes",
                                           undo ? .destructive : .primary, returnKey: false))
        case .finished:
            buttons = [again, SheetButtonSpec("done", "Done", .primary, escapeKey: true)]
        }
        return SheetSpec(title: title, buttons: buttons)
    }

    func perform(_ id: String) async {
        switch id {
        case "shellReview": await load(review: true)
        case "shellAgain": await load()
        case "shellApply": await apply()
        default: break
        }
    }
}

struct ShellChecklistView: View {
    let model: ShellChecklist

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            switch model.phase {
            case .loading: ProgressView("Checking shell files…")
            case .applying: ProgressView("Saving shell changes…")
            case .finished: Text(model.message).uiWrapping().textSelection(.enabled)
            case .choosing, .reviewing:
                Text(model.phase == .choosing ? "Which files should change?" : "Review \(model.rows.count) selected files")
                    .font(UIType.font(.body).weight(.medium))
                Text(model.explanation).uiExplanation()
                if !model.message.isEmpty { Text(model.message).uiExplanation() }
                ForEach(model.rows) { row in
                    ShellFileView(model: model, row: row)
                }
            }
        }
    }
}

private struct ShellFileView: View {
    let model: ShellChecklist
    let row: ShellFile

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[1]) {
            if model.phase == .choosing && row.selectable {
                Toggle(row.label, isOn: Binding(
                    get: { model.selected.contains(row.id) },
                    set: { model.select(row, enabled: $0) }
                ))
                .toggleStyle(.checkbox)
                .accessibilityLabel("\(row.label) in \(row.file)")
            } else {
                Text(row.label).font(UIType.font(.body).weight(.medium))
            }
            if let reason = model.recommendations[row.shell] { Text(reason).uiExplanation() }
            Text(row.file).font(UIType.font(.path)).uiWrapping().textSelection(.enabled)
            if let target = row.target, target != row.file {
                Text("Target \(target)").font(UIType.font(.path)).uiWrapping().textSelection(.enabled)
            }
            Text(row.scope).uiExplanation()
            if !row.ownership.isEmpty { Text(row.ownership).uiExplanation() }
            Text(row.line).font(UIType.font(.path)).uiWrapping().textSelection(.enabled)
        }
        .accessibilityElement(children: .contain)
    }
}
