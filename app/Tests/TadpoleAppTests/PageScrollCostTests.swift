import SwiftUI
import XCTest
import TadpoleClient
import TadpoleEnroll
@testable import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport
import TadpoleUI

/// Keep the shared page and body layout role used by MainSectionContent. Previously,
/// observing the global frames of the column and body used to deliver changes on every scroll step.
@MainActor
final class PageScrollCostTests: XCTestCase {
    // Alternate short rows with a mixed-reach explanation, a recorded file and a second button.
    private struct Programs: SetupRunner {
        let count: Int
        func run(arguments: [String]) async throws -> SetupRunOutput {
            let rows = (0..<count).map { i in
                let state = i.isMultiple(of: 2) ? """
                "state":"working","state_text":"Working","process_reach":{"reach":"mixed","readable":5,"shim_first":2},
                "wired":{"mechanism":"path_line","file":"~/.zprofile"},"seen_within_7_days":true
                """ : """
                "state":"not_set_up","state_text":"Installed, not set up"
                """
                return """
                {"id":"app-\(i)","name":"Editor \(i)","installed":true,"supported":true,\(state)}
                """
            }
            let output = """
            {"shell_plan_version":1,"service_running":true,"launchers":[\(rows.joined(separator: ","))]}
            """
            return SetupRunOutput(exitCode: 0, stdout: output, stderr: "")
        }
    }

    private struct Paused: SettingsPerformer, ShimProbe {
        let count: Int
        func check() -> ShimState { .first(dir: "/example/bin") }
        func settings() async throws -> SettingsGetResult { try golden("settings.get") }
        func set(_ app: AppSettingsPatch) async throws -> SettingsView { throw ClientError.notConnected }
        func repos() async throws -> [Repo] {
            let list: ReposListResult = try golden("repos.list") { result in
                guard let base = (result["repos"] as? [[String: Any]])?.first else { return }
                result["repos"] = (0..<count).map { i in
                    var repo = base
                    repo["id"] = "repo-\(i)"
                    repo["display_name"] = "Project \(i)"
                    repo["management"] = "paused"
                    return repo
                }
            }
            return list.repos
        }
    }

    func testLaunchersScrollCost() async throws {
        for count in [12, 160] {
            let model = LaunchersModel(runner: Programs(count: count))
            await model.refresh()
            XCTAssertEqual(model.presentation?.rows.count, count)
            XCTAssertEqual(model.list?.launchers.filter { $0.processReach?.isMixed == true }.count, count / 2)
            let coverage = CoverageExplanation.make(status: try golden("diagnostics.status"))
            // The page as the window draws it since the owner decision of 2026-12-15: the summary, one list with what the
            // service saw merged into its rows, and the footnote.
            let seen = coverage.launchers.map {
                LauncherSeen(id: $0.launcher, name: $0.name, label: $0.label, detail: $0.detail, isCovered: $0.isCovered)
            }
            measurePage("Launchers", count: count) {
                VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                    LauncherCoverageSummaryView(explanation: coverage, isExpanded: .constant(false))
                    LaunchersSectionView(model: model, seen: seen, about: [coverage.purpose])
                    LauncherCoverageFootnote(explanation: coverage)
                }
            }
        }
    }

    func testSettingsScrollCost() async throws {
        for count in [12, 160] {
            let source = Paused(count: count)
            let model = SettingsModel(performer: source, status: try .seededFromGolden(), shim: source)
            model.refreshDate = { Date(timeIntervalSince1970: 0) }
            await model.refresh()
            XCTAssertEqual(model.presentation.pausedRows.count, count)
            // Folded (owner decision 2026-12-15) the long list is behind one line; open it, so the page that is measured
            // still carries every paused repository.
            model.setOpen(.paused, true)
            let info = AboutInfo(appVersion: "1", installedVersion: "1", updatePending: false)
            measurePage("Settings", count: count) {
                SettingsScreen(model: model, onAbout: {}, updates: UpdatesModel(info: { info }), info: AboutModel(info: { info }))
            }
        }
    }

    private func measurePage(_ title: String, count: Int, @ViewBuilder content: () -> some View) {
        let probe = ScrollCostProbe(ScreenPage {
            Text(title).font(UIType.font(.title)).accessibilityAddTraits(.isHeader)
            content().pageLayoutRole(.body)
        })
        defer { probe.close() }
        XCTAssertTrue(probe.isOffscreen)
        // The short fixtures have about a screen to travel. Use smaller steps for enough samples.
        let report = probe.run(title, rows: count, step: 12)
        if ScrollBudget.printsReports || ScrollBudget.timingEnabled { print(report) }
        XCTAssertGreaterThan(report.frames, 20)
        XCTAssertGreaterThan(probe.scrollOffset, 240, "\(title) must actually scroll")
        if ScrollBudget.timingEnabled {
            XCTAssertLessThanOrEqual(report.cpuMedian, ScrollBudget.medianCPU, "\(report)")
            XCTAssertLessThanOrEqual(report.cpuP95, ScrollBudget.p95CPU, "\(report)")
            XCTAssertLessThanOrEqual(report.dragToEndCPU, ScrollBudget.dragToEndCPU, "\(report)")
        }
    }
}
