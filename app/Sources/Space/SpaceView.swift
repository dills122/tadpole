import SwiftUI
import TadpoleCore
import TadpoleUI

/// The space screen of one repository: a table of worktrees, largest first, each with a bar, and
/// the details of one row a click away. Read only. The scan button walks the disk; it never changes a file.
public struct SpaceView: View {
    let model: SpaceModel

    public init(model: SpaceModel) { self.model = model }

    public var body: some View {
        SpaceContentView(
            presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError, loadErrorDetails: model.loadErrorDetails,
            isFromLastTime: model.showsFromLastTimeNotice,
            onScan: { id in Task { await model.scan(worktreeId: id) } },
            onScanAll: { Task { await model.scanAll() } },
            onStop: { model.stopScans() },
            onRetry: { Task { await model.refresh() } })
        .updatedAt(model.lastUpdated)
    }
}

/// Column widths of the table, so the header and every row line up.
enum SpaceColumns {
    static let bar: CGFloat = 96
    static let number: CGFloat = 84
    static let reclaimable: CGFloat = 104
    static let scan: CGFloat = 56
}

/// One line or two (swift audit A2). The one-line row keeps about 492 pt of fixed columns, so at the narrowest supported
/// content width (an 860 pt window with the sidebar dragged to its 280 pt maximum: 540 pt, 525 pt beside a legacy scroller)
/// the worktree's name was left 33 to 48 pt. Narrower than `compactBelow` the bar is left out (it is a picture beside the
/// number) and Scan moves to the line under the name, so the name keeps `titleMinimum`, the floor Cleanup's two-line row
/// uses (#665). The header and every row read the same rule at the same width, so they line up.
enum SpaceColumnsLayout {
    static let titleMinimum: CGFloat = 180
    /// A vertical legacy scroller takes this much from the list's width.
    static let scrollerAllowance: CGFloat = 16
    /// The chevron, its gap, the columns after the name and the gaps between them, in the one-line row.
    static var fixedWidth: CGFloat {
        let c = SpaceColumns.self
        return UIShape.iconColumn + UISpacing.betweenRows + c.bar + c.number * 2 + c.reclaimable + c.scan + UISpacing.betweenRows * 5
    }
    static var compactBelow: CGFloat { fixedWidth + titleMinimum + scrollerAllowance }

    static func isCompact(width: CGFloat) -> Bool { width < compactBelow }
}

/// A worktree's row in the list: the section and the layout it is drawn in.
struct SpaceListRow: Identifiable, Equatable, Sendable {
    let section: SpacePresentation.Section
    let isCompact: Bool
    var id: String { section.id }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct SpaceContentView: View {
    let presentation: SpacePresentation
    let hasLoaded: Bool
    let loadError: String?
    let loadErrorDetails: String?
    let isFromLastTime: Bool
    let onScan: (String) -> Void
    let onScanAll: () -> Void
    let onStop: () -> Void
    /// The failed first load's button: reads the list again (issue #669).
    let onRetry: (() -> Void)?
    @State private var showsNotice = false
    @State private var isCompact = false

    public init(
        presentation: SpacePresentation, hasLoaded: Bool = true, loadError: String? = nil, loadErrorDetails: String? = nil, isFromLastTime: Bool = false,
        onScan: @escaping (String) -> Void = { _ in }, onScanAll: @escaping () -> Void = {},
        onStop: @escaping () -> Void = {}, onRetry: (() -> Void)? = nil
    ) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.loadErrorDetails = loadErrorDetails
        self.isFromLastTime = isFromLastTime
        self.onScan = onScan
        self.onScanAll = onScanAll
        self.onStop = onStop
        self.onRetry = onRetry
    }

    /// What the body shows: the one rule is `ListContent` in the shared kernel (issue #669, #526 F8).
    typealias Content = ListContent

    static func content(hasLoaded: Bool, loadError: String?, isEmpty: Bool) -> Content {
        ListContent.classify(hasLoaded: hasLoaded, loadError: loadError, isEmpty: isEmpty)
    }

    static func showsRefreshBanner(hasLoaded: Bool, loadError: String?) -> Bool {
        ListContent.showsRefreshBanner(hasLoaded: hasLoaded, loadError: loadError)
    }

    static func failedMessage(_ reason: String) -> String { "Could not load the worktrees: \(reason)" }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let loadError, Self.showsRefreshBanner(hasLoaded: hasLoaded, loadError: loadError) {
                RefreshFailedBanner(loadError, details: loadErrorDetails)
            }
            if isFromLastTime, loadError == nil {
                InlineBanner(tone: .neutral, message: "This is the list from the last time you looked. Refreshing…")
                    .presenceMark("space.fromLastTime")
            }
            toolbarRow
            switch Self.content(hasLoaded: hasLoaded, loadError: loadError, isEmpty: presentation.sections.isEmpty) {
            case .loading:
                CenteredLoading("Loading worktrees")
            case .failed(let reason):
                InlineBanner(
                    tone: .caution, message: Self.failedMessage(reason), details: loadErrorDetails,
                    actionTitle: onRetry == nil ? nil : "Retry", action: onRetry)
            case .empty:
                EmptyStateView(symbol: "tray", title: "No worktrees", message: "This repository has no worktrees yet.")
            case .rows:
                // The standard long list (issue #700): lazy, lean rows (drawn disclosure and Scan, no AppKit view per
                // row), one keyboard stop; the list keeps which rows are open.
                UILongList(
                    "Worktrees by disk space",
                    // The layout is part of the row's value: the list rebuilds a row only when its value changes.
                    sections: [UIListSection(id: "worktrees", rows: presentation.sections.map { SpaceListRow(section: $0, isCompact: isCompact) })],
                    onMenu: { id, anchor in showMenu(id, anchor) },
                    rowHeight: .selfSizing(minimum: SpaceRowView.minimumHeight)
                ) { _ in
                    VStack(spacing: 0) {
                        header
                        Divider()
                    }
                } row: { row, context in
                    SpaceRowView(
                        section: row.section, isExpanded: context.isExpanded, isCompact: row.isCompact,
                        onToggle: { context.toggleExpansion() }, onScan: onScan)
                }
                Text(SpacePresentation.snapshotCaveat).uiExplanation()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: Bool.self) { SpaceColumnsLayout.isCompact(width: $0.size.width) } action: { isCompact = $0 }
        .presenceMark("space")
    }

    /// Control-Return on the focused row: its actions, at the row. The keyboard's way to scan one worktree (A1).
    private func showMenu(_ id: String, _ anchor: UIRowMenu.Anchor) {
        guard let section = presentation.sections.first(where: { $0.id == id }) else { return }
        let items = SpaceRowView.menuItems(for: section, onScan: onScan)
        if !items.isEmpty { UIRowMenu.popUp(UIRowMenu.make(items), at: anchor) }
    }

    /// "What these numbers are" behind an (i) button, and Scan all.
    private var toolbarRow: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Button { showsNotice.toggle() } label: {
                Label("What these numbers are", systemImage: "info.circle")
            }
            .buttonStyle(.borderless)
            .popover(isPresented: $showsNotice, arrowEdge: .bottom) {
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    ForEach(presentation.notice, id: \.self) { Text($0).uiExplanation() }
                    Text(SpacePresentation.snapshotCaveat).uiExplanation()
                }
                .padding(UISpacing.scale[3])
                .frame(width: 360)
            }
            Spacer(minLength: UISpacing.betweenRows)
            Button("Scan all") { onScanAll() }
                .disabled(!presentation.canScanAll)
                .help("Measure the folders Git ignores in every worktree, one after the other. Changes no file.")
            Button("Stop") { onStop() }
                .disabled(!presentation.canStop)
                .accessibilityLabel("Stop scanning ignored folders")
                .help("Stop the scan. Nothing from a stopped scan is kept; changes no file.")
        }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Text("Worktree").frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, UIShape.iconColumn + UISpacing.betweenRows)
                .uiReportFrame("space.header.worktree")
            Text("Private")
                .frame(width: isCompact ? SpaceColumns.number : SpaceColumns.bar + SpaceColumns.number + UISpacing.betweenRows,
                       alignment: .trailing)
            Text("Shared").frame(width: SpaceColumns.number, alignment: .trailing)
            Text("Reclaimable").frame(width: SpaceColumns.reclaimable, alignment: .trailing)
            if !isCompact { Color.clear.frame(width: SpaceColumns.scan, height: 1) }
        }
        .font(UIType.font(.subheadline).weight(.medium))
        .foregroundStyle(.primary)
        .padding(.vertical, UISpacing.scale[0])
    }
}

/// One worktree: name and bar and numbers on a line, the ignored-folders summary under it, and the details
/// (the full sentences and the folder list) when the row is opened. A lean row of the standard long list (issue #700):
/// the disclosure and Scan are drawn controls, so a row scrolling in builds no AppKit view.
struct SpaceRowView: View, Equatable {
    let section: SpacePresentation.Section
    let isExpanded: Bool
    /// Narrow list: no bar, and Scan on the second line (`SpaceColumnsLayout`).
    var isCompact = false
    let onToggle: @MainActor () -> Void
    let onScan: (String) -> Void

    /// The shortest a row is (the name line, the folders line and the padding), the list's first estimate.
    static let minimumHeight: CGFloat = 40

    /// The row's actions menu (Control-Return): scan this worktree's ignored folders, when it can be scanned now.
    static func menuItems(for section: SpacePresentation.Section, onScan: @escaping (String) -> Void) -> [UIRowMenuItem?] {
        section.canScan ? [UIRowMenuItem("Scan ignored folders") { onScan(section.id) }] : []
    }

    nonisolated static func == (a: SpaceRowView, b: SpaceRowView) -> Bool {
        a.section == b.section && a.isExpanded == b.isExpanded && a.isCompact == b.isCompact
    }

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                UIListDisclosure(
                    isExpanded: isExpanded, accessibilityLabel: "\(section.title), \(isExpanded ? "hide" : "show") details",
                    toggle: onToggle
                ) {
                    Text(section.title).font(UIType.font(.body).weight(.medium)).uiPathLine().help(section.title)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .accessibilityValue(AccessibilityWords.disclosure(isExpanded))
                .uiReportFrame("space.disclosure.\(section.id)")
                if section.isMeasured {
                    if !isCompact {
                        SpaceBar(fraction: section.barFraction).frame(width: SpaceColumns.bar, height: 8)
                            .accessibilityHidden(true)
                    }
                    Text(section.privateText).font(UIType.font(.body)).monospacedDigit().accessibilityLabel(section.privateLabel)
                        .frame(width: SpaceColumns.number, alignment: .trailing)
                    Text(section.sharedText).font(UIType.font(.body)).monospacedDigit().accessibilityLabel(section.sharedLabel).foregroundStyle(UITextColor.content)
                        .frame(width: SpaceColumns.number, alignment: .trailing)
                    Text(section.reclaimableText).font(UIType.font(.body)).monospacedDigit().accessibilityLabel(section.reclaimableLabel)
                        .frame(width: SpaceColumns.reclaimable, alignment: .trailing)
                        .help(section.reclaimableText == SpacePresentation.notRemovableWords
                            ? "This is the main checkout. Tadpole never removes it." : "")
                } else {
                    Text(section.privateText).font(UIType.font(.body)).foregroundStyle(UITextColor.content)
                        .frame(width: (isCompact ? 0 : SpaceColumns.bar + UISpacing.betweenRows) + SpaceColumns.number * 2
                            + SpaceColumns.reclaimable + UISpacing.betweenRows * 2, alignment: .trailing)
                }
                if !isCompact { scanButton }
            }
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Text(section.foldersText).font(UIType.font(.callout)).foregroundStyle(UITextColor.content).uiWrapping()
                    .frame(maxWidth: .infinity, alignment: .leading)
                if isCompact { scanButton }
            }
            .padding(.leading, UIShape.iconColumn + UISpacing.betweenRows)
            if isExpanded {
                SpaceSectionView(section: section, showsHeader: false)
                    .padding(.leading, UIShape.iconColumn + UISpacing.betweenRows)
            }
        }
        .padding(.vertical, UISpacing.scale[1])
        .overlay(alignment: .bottom) { Divider() }
        .accessibilityElement(children: .contain)
    }

    private var scanButton: some View {
        UIListRowButton(
            "Scan", style: .bordered, isEnabled: section.canScan,
            accessibilityLabel: "Scan ignored folders of \(section.title)", action: { onScan(section.id) })
            .frame(width: SpaceColumns.scan, alignment: .trailing)
            .uiReportFrame("space.scan.\(section.id)")
    }
}

/// A horizontal bar: the share of the largest row. A picture beside the number, which is the fact.
struct SpaceBar: View {
    let fraction: Double

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(Color.secondary.opacity(0.15))
                Capsule().fill(Color.accentColor).frame(width: max(0, proxy.size.width * fraction))
            }
        }
    }
}

/// The details of one worktree: its path, every sentence the service and the scan gave, the folders and the advice.
struct SpaceSectionView: View {
    let section: SpacePresentation.Section
    var showsHeader = true

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            if showsHeader { Text(section.title).font(UIType.font(.body).weight(.medium)).uiPathLine().help(section.title) }
            Text(section.path).font(UIType.font(.path)).foregroundStyle(UITextColor.content).uiWrapping()
                .textSelection(.enabled).help(section.path)
            Text(section.physicalText).font(UIType.font(.callout)).uiWrapping()
            Text(section.scanText).uiExplanation()
            if let total = section.logicalTotalText { Text(total).font(UIType.font(.callout)).uiWrapping() }
            ForEach(section.directories) { d in
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    Text(d.name).font(UIType.font(.callout).weight(.medium)).uiWrapping()
                    Text(d.logicalText).font(UIType.font(.subheadline)).uiWrapping()
                    if !d.allocatedText.isEmpty { Text(d.allocatedText).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.content).uiWrapping() }
                    if !d.linksText.isEmpty { Text(d.linksText).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.content).uiWrapping() }
                }
                .padding(.leading, UISpacing.scale[2])
            }
            if let loose = section.looseFilesText {
                Text(loose).font(UIType.font(.subheadline)).uiWrapping().padding(.leading, UISpacing.scale[2])
            }
            ForEach(section.advice, id: \.self) {
                Label($0, systemImage: "lightbulb").font(UIType.font(.subheadline)).foregroundStyle(UITextColor.content).uiWrapping()
            }
            ForEach(section.buildAdvice) { item in
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    if item.kind == .warning {
                        UIToneLabel(item.text, symbol: "exclamationmark.triangle", tone: .caution, font: UIType.font(.subheadline))
                            .uiWrapping()
                    } else {
                        Label(item.text, systemImage: "lightbulb").font(UIType.font(.subheadline)).foregroundStyle(UITextColor.content)
                            .uiWrapping()
                    }
                    Link("Read the evidence", destination: item.docURL).font(UIType.font(.subheadline))
                        .padding(.leading, UISpacing.scale[3] + UISpacing.scale[0])
                        .uiPointer()
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
