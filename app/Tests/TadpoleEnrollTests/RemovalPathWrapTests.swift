import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleEnroll

/// Swift audit C4 (A11): the removal review's path is the last thing a person reads before deleting a folder. A long path
/// wraps so its whole text shows, and is never cut in the middle, where two long paths that differ only there look alike.
@MainActor
final class RemovalPathWrapTests: XCTestCase {
    static let longPath = "/Users/someone/Developer/clients/acme-corporation/worktrees/payments-service/"
        + "refactor-of-the-ledger-reconciliation-job/packages/reconciliation-engine-extended-checkout"

    func pathFrame(_ path: String, width: CGFloat) async throws -> CGRect {
        let fake = FakeRemoval()
        fake.preview = { r in
            var p = r["preview"] as! [String: Any]
            p["path"] = path
            r["preview"] = p
        }
        let model = RemoveWorktreeModel(performer: fake)
        await model.open(worktreeId: "wt_feat01")
        guard case .reviewing = model.phase else { XCTFail("not reviewing: \(model.phase)"); throw CancellationError() }
        let f = FrameReader.frames(UIFrameReportKey.self, of: RemoveWorktreeView(model: model), width: width, height: 800)
        return try XCTUnwrap(f["remove.path"], "\(f.keys.sorted())")
    }

    func testALongPathWrapsInsteadOfBeingCutInTheMiddle() async throws {
        let short = try await pathFrame("/tmp/r", width: 520)
        let long = try await pathFrame(Self.longPath, width: 520)
        XCTAssertGreaterThan(long.height, short.height * 1.5, "the long path is on \(long.height / short.height) lines")
    }
}
