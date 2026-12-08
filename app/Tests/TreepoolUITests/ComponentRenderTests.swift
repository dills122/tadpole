import AppKit
import SwiftUI
import XCTest
import TreepoolClient
@testable import TreepoolUI

/// Draws each shared part offscreen in light and dark. No screenshot comparison: the look has not
/// been seen on a screen. [unverified]
@MainActor
final class ComponentRenderTests: XCTestCase {
    private func render<V: View>(_ view: V, scheme: ColorScheme, _ what: String,
                                 file: StaticString = #filePath, line: UInt = #line) -> CGSize {
        let host = NSHostingView(rootView: view.environment(\.colorScheme, scheme).frame(width: 360))
        host.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
        let size = host.fittingSize
        XCTAssertGreaterThan(size.width, 0, what, file: file, line: line)
        XCTAssertGreaterThan(size.height, 0, what, file: file, line: line)
        host.frame = CGRect(origin: .zero, size: size)
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else {
            XCTFail("\(what): no bitmap", file: file, line: line)
            return size
        }
        host.cacheDisplay(in: host.bounds, to: rep)
        XCTAssertNotNil(rep.cgImage, what, file: file, line: line)
        return size
    }

    func testStatusChipDrawsForEveryChipInBothSchemes() {
        for scheme in [ColorScheme.light, .dark] {
            for d in [StatusMapping.coverage(.missed), StatusMapping.localChanges(.changes),
                      StatusMapping.cleanup(.needsReview), StatusMapping.cleanup(.readyToRemove),
                      StatusMapping.presence(.missing)!, StatusMapping.presence(.volumeOffline)!,
                      StatusMapping.repository(management: .paused, availability: .moved)[0]] {
                let size = render(StatusChip(d), scheme: scheme, "\(d.words) \(scheme)")
                XCTAssertGreaterThanOrEqual(size.height, UIShape.chipHeight, d.words)
            }
        }
    }

    func testPlainStatusDrawsForEveryPlainStateInBothSchemes() {
        for scheme in [ColorScheme.light, .dark] {
            for d in [StatusMapping.coverage(.managed), StatusMapping.coverage(.pending), StatusMapping.localChanges(.clean),
                      StatusMapping.merge(.notConfirmed), StatusMapping.protection(.locked)] {
                _ = render(StatusLabel(d), scheme: scheme, "\(d.words) \(scheme)")
            }
        }
    }

    func testStatusViewPicksChipOrPlainFromTheDescriptor() {
        _ = render(StatusView(StatusMapping.coverage(.missed)), scheme: .light, "chip")
        _ = render(StatusView(StatusMapping.coverage(.managed)), scheme: .light, "plain")
    }

    func testEmptyStateDrawsWithAndWithoutAnAction() {
        for scheme in [ColorScheme.light, .dark] {
            _ = render(EmptyStateView(symbol: "tray", title: "No repositories yet",
                                      message: "Enroll a repository to start managing its worktrees."),
                       scheme: scheme, "no action")
            _ = render(EmptyStateView(symbol: "tray", title: "No repositories yet",
                                      message: "Enroll a repository to start managing its worktrees.",
                                      actionTitle: "Enroll Repository…", action: {}),
                       scheme: scheme, "action")
            _ = render(EmptyStateView(icon: Image(systemName: "leaf"), title: "Nothing is ready to remove."),
                       scheme: scheme, "custom icon, no message")
        }
    }

    func testInlineBannerDrawsInEveryTone() {
        for scheme in [ColorScheme.light, .dark] {
            for tone in [StatusTone.caution, .critical, .neutral, .good] {
                _ = render(InlineBanner(tone: tone, message: "Could not refresh: the service did not answer."),
                           scheme: scheme, "banner \(tone)")
            }
            _ = render(InlineBanner(tone: .caution, message: "The service is not running.",
                                    actionTitle: "Start service", action: {}),
                       scheme: scheme, "banner with action")
        }
    }

    func testBannerGrowsWithLongText() {
        let short = render(InlineBanner(tone: .caution, message: "Short."), scheme: .light, "short")
        let long = render(InlineBanner(tone: .caution, message: String(repeating: "A long sentence about the service. ", count: 8)),
                          scheme: .light, "long")
        XCTAssertGreaterThan(long.height, short.height)
    }
}
