import SwiftUI

// Item UI-7: the frame of every sheet (docs/design/app-ui.md 4.6.6): a title, content that scrolls
// above a fixed button row, buttons named for what they do, Escape cancels, and Return never
// confirms a destructive step. The rules are values (`SheetButtonSpec`), so they are tested without a
// view.

/// The symbols a destructive button may wear. The trash can means a file or folder is deleted, and only that;
/// a button that forgets or takes back something says so with its own symbol (issue #612).
public enum SheetSymbol {
    /// The action deletes a folder or file on disk.
    public static let deletes = "trash"
    /// The action only makes Tadpole forget something; no file is deleted.
    public static let forgets = "minus.circle"
    /// The action takes back a change Tadpole made earlier.
    public static let undoes = "arrow.uturn.backward"
}

/// One button of a sheet's footer, as a value: what it is called, how it looks, and which keys reach it.
public struct SheetButtonSpec: Equatable, Sendable, Identifiable {
    public enum Kind: Equatable, Sendable {
        /// Cancel: closes without doing anything. Answers Escape.
        case cancel
        /// The ordinary next step (Continue, Done, Pause). May answer Return.
        case primary
        /// An undoable action that is not a destructive one, shown plain (Choose folder…).
        case secondary
        /// Deletes or cannot be undone. Never answers Return.
        case destructive
    }

    public let id: String
    public let title: String
    public let kind: Kind
    public let isEnabled: Bool
    /// Shown on the leading edge of the footer, away from the Cancel and confirm pair.
    public let leading: Bool
    /// Answers Return. A destructive button never does, whatever is asked for here.
    public let answersReturn: Bool
    /// A finished, nonworking result may dismiss with Escape as well as Return.
    public let dismissesOnEscape: Bool
    public let help: String?
    /// What VoiceOver reads when it is not the title: a destructive button names what it deletes.
    public let accessibilityLabel: String?
    /// A symbol drawn before a destructive button's words (`SheetSymbol`); `nil` draws none. Ignored by other kinds.
    public let symbol: String?

    public init(
        _ id: String, _ title: String, _ kind: Kind, enabled: Bool = true, leading: Bool = false,
        returnKey: Bool = false, help: String? = nil, accessibilityLabel: String? = nil, symbol: String? = nil, escapeKey: Bool = false
    ) {
        self.id = id
        self.title = title
        self.kind = kind
        self.isEnabled = enabled
        self.leading = leading
        self.answersReturn = kind == .destructive ? false : returnKey
        self.dismissesOnEscape = kind == .cancel || (kind == .primary && escapeKey)
        self.help = help
        self.accessibilityLabel = accessibilityLabel
        self.symbol = symbol
    }

    public var answersEscape: Bool { dismissesOnEscape }
}

/// A sheet's title and buttons for one state of its dialog.
public struct SheetSpec: Equatable, Sendable {
    public let title: String
    /// Red header: the sheet is a force step, or something that cannot be undone.
    public let isWarning: Bool
    public let buttons: [SheetButtonSpec]

    public init(title: String, isWarning: Bool = false, buttons: [SheetButtonSpec]) {
        self.title = title
        self.isWarning = isWarning
        self.buttons = buttons
    }

    /// The rules of 4.6.6 and F10 for any sheet: at most one button answers Return and it is not a
    /// destructive one, at most one answers Escape (Cancel or an explicit result dismissal), and a destructive button is
    /// never the only way out.
    public var followsTheRules: Bool {
        let returns = buttons.filter(\.answersReturn)
        let escapes = buttons.filter(\.answersEscape)
        return returns.count <= 1 && returns.allSatisfy { $0.kind != .destructive }
            && escapes.count <= 1 && escapes.allSatisfy { $0.kind == .cancel || $0.kind == .primary }
            && (buttons.allSatisfy { $0.kind != .destructive } || buttons.contains { $0.kind == .cancel || $0.kind == .primary })
    }
}

/// A sheet: title, content in a scroll area that never makes the sheet taller than `maxHeight`, a
/// divider and the button row that stays put however long the content is.
public struct UISheet<Content: View>: View {
    @Environment(\.sheetNotice) private var notice
    private let spec: SheetSpec
    private let width: CGFloat
    private let perform: (String) -> Void
    private let content: Content

    /// The most a sheet is tall (4.2). The content gets what is left under the title and the buttons. 500 is the
    /// main window's smallest height (540) less a 40 pt margin, so the buttons are never below the window's edge
    /// (issue #603); it was 600.
    public static var maxHeight: CGFloat { 500 }
    /// Historical short-title measurement, retained for callers comparing ordinary sheets.
    /// Layout measures the actual chrome; this value is never subtracted from the budget.
    public static var chromeHeight: CGFloat { 117 }

    public init(
        _ spec: SheetSpec, width: CGFloat = 520, perform: @escaping (String) -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.spec = spec
        self.width = width
        self.perform = perform
        self.content = content()
    }

    public var body: some View {
        BoundedColumn(maxHeight: Self.maxHeight) {
            VStack(alignment: .leading, spacing: 0) {
                if let notice {
                    InlineBanner(tone: .neutral, message: notice)
                        .padding([.horizontal, .top], UISpacing.windowInset)
                }
                HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                    if spec.isWarning {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red).accessibilityHidden(true)
                    }
                    Text(spec.title)
                        .font(UIType.font(.headline))
                        // Primary even for a warning: red text measured 3.57:1 in light (UI pass 2); the red symbol beside it
                        // carries the warning.
                        .foregroundStyle(Color.primary)
                        .uiWrapping()
                        .accessibilityAddTraits(.isHeader)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding([.horizontal, .top], UISpacing.windowInset)
                .padding(.bottom, UISpacing.scale[2])
            }
        } content: {
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, UISpacing.windowInset)
                .padding(.vertical, UISpacing.scale[0])
        } footer: {
            VStack(spacing: 0) {
                Divider().padding(.top, UISpacing.scale[2])
                SheetFooter(buttons: spec.buttons, perform: perform)
                    .padding(.horizontal, UISpacing.windowInset)
                    .padding(.vertical, UISpacing.scale[2])
            }
        }
        .frame(width: width)
        .fixedSize(horizontal: false, vertical: true)
        // Only the sheet's own actions close it; Escape uses the enabled dismissal action.
        .interactiveDismissDisabled()
        .onExitCommand {
            if let button = spec.buttons.first(where: { $0.answersEscape && $0.isEnabled }) { perform(button.id) }
        }
    }
}

private struct SheetNoticeKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

public extension EnvironmentValues {
    /// A notice within the sheet's total height, above its title.
    var sheetNotice: String? {
        get { self[SheetNoticeKey.self] }
        set { self[SheetNoticeKey.self] = newValue }
    }
}

/// The button row: leading buttons on the left, then a spacer, then Cancel and the confirm button.
struct SheetFooter: View {
    let buttons: [SheetButtonSpec]
    let perform: (String) -> Void

    var body: some View {
        HStack(spacing: UISpacing.betweenRows) {
            ForEach(buttons.filter(\.leading)) { button($0) }
            Spacer(minLength: UISpacing.betweenRows)
            ForEach(buttons.filter { !$0.leading }) { button($0) }
        }
    }

    @ViewBuilder private func button(_ spec: SheetButtonSpec) -> some View {
        let base = Button { perform(spec.id) } label: {
            if spec.kind == .destructive {
                // The red is a symbol, the words are primary: red words measured 3.57:1 on white in light, under the 4.5:1
                // floor (design 4.9, issue #600). The words still say what it deletes; colour is not the only cue.
                HStack(spacing: UISpacing.scale[0]) {
                    if let symbol = spec.symbol {
                        Image(systemName: symbol).foregroundStyle(spec.isEnabled ? Color.red : Color.gray).accessibilityHidden(true)
                    }
                    Text(spec.title)
                }
            } else {
                Text(spec.title)
            }
        }
        .disabled(!spec.isEnabled)
        .help(spec.help ?? "")
        .accessibilityLabel(spec.accessibilityLabel ?? spec.title)
        switch spec.kind {
        case .cancel:
            base.keyboardShortcut(.cancelAction)
        case .primary:
            if spec.answersReturn {
                base.buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
            } else {
                base.buttonStyle(.bordered)
            }
        case .secondary:
            base.buttonStyle(.bordered)
        case .destructive:
            // Never the Return key: a deleting button is pressed on purpose.
            base.buttonStyle(.bordered)
        }
    }
}
