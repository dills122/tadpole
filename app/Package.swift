// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "Tadpole",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "TadpoleClient", targets: ["TadpoleClient"]),
        .library(name: "TadpoleRepos", targets: ["TadpoleRepos"]),
        .library(name: "TadpoleWorktrees", targets: ["TadpoleWorktrees"]),
        .library(name: "TadpoleEnroll", targets: ["TadpoleEnroll"]),
        .library(name: "TadpoleSpace", targets: ["TadpoleSpace"]),
        .library(name: "TadpoleCleanup", targets: ["TadpoleCleanup"]),
        .library(name: "TadpoleRemove", targets: ["TadpoleRemove"]),
        .library(name: "TadpoleSettings", targets: ["TadpoleSettings"]),
        .library(name: "TadpoleSetup", targets: ["TadpoleSetup"]),
        .library(name: "TadpoleUI", targets: ["TadpoleUI"]),
        .library(name: "TadpoleApp", targets: ["TadpoleApp"]),
        .executable(name: "TadpoleMenuBar", targets: ["TadpoleMenuBar"]),
    ],
    // The one third-party package in the app (owner decision 2026-12-09, docs/design/updates.md): Sparkle,
    // the update client for the app bundle. Pinned to an exact version on purpose: scripts/audit-no-network.sh
    // (rule 5) and scripts/make-sbom.sh fail on any other package or any other version, so a bump is a
    // deliberate edit of scripts/lib-sparkle.sh and this line together. Only TadpoleApp depends on it.
    dependencies: [
        .package(url: "https://github.com/sparkle-project/Sparkle", exact: "2.10.1"),
    ],
    targets: [
        // Item 3.1: models, daemon client and launch agent registration (no UI).
        .target(name: "TadpoleClient", path: "Sources/Client"),
        // Item 3.2: All repositories view and its presentation model.
        .target(name: "TadpoleRepos", dependencies: ["TadpoleClient", "TadpoleUI"], path: "Sources/Repos"),
        // Item 3.3: repository and worktree view and its presentation model.
        .target(name: "TadpoleWorktrees", dependencies: ["TadpoleClient", "TadpoleRepos", "TadpoleUI"], path: "Sources/Worktrees"),
        // Item 3.4: enroll, pause, resume, remove dialogs and honest launcher coverage wording.
        .target(name: "TadpoleEnroll", dependencies: ["TadpoleClient", "TadpoleRepos", "TadpoleUI"], path: "Sources/Enroll"),
        // Item 4.6: space screen (ignored bytes by directory, package manager detection).
        .target(name: "TadpoleSpace", dependencies: ["TadpoleClient", "TadpoleRepos", "TadpoleUI"], path: "Sources/Space"),
        // Item 4.6: cleanup screen over cleanup.candidates and cleanup.remove.
        .target(name: "TadpoleCleanup", dependencies: ["TadpoleClient", "TadpoleRepos", "TadpoleUI"], path: "Sources/Cleanup"),
        // Item 5.5: removal screens, the single-worktree flow and the separate force flow.
        .target(name: "TadpoleRemove", dependencies: ["TadpoleClient", "TadpoleRepos", "TadpoleEnroll", "TadpoleUI"], path: "Sources/Remove"),
        // Item 3.5: settings and attention (low space, inactivity, paused, service and shim guidance).
        .target(name: "TadpoleSettings", dependencies: ["TadpoleClient", "TadpoleRepos", "TadpoleUI"], path: "Sources/Settings"),
        // Item #347: the first-run setup screens. They run the bundled `tadpole setup --json` and draw its
        // answer; they never repeat a setup step themselves.
        .target(name: "TadpoleSetup", dependencies: ["TadpoleUI"], path: "Sources/Setup"),
        // Item UI-0: type styles, spacing, status chips, empty state and banner shared by every
        // screen (docs/design/app-ui.md 4.3 and 4.4). Reads the daemon enums, owns no state.
        .target(name: "TadpoleUI", dependencies: ["TadpoleClient"], path: "Sources/UI"),
        // Item 3.1: SwiftUI views and the app model. Main/ is the executable below.
        .target(
            name: "TadpoleApp",
            dependencies: [
                "TadpoleClient", "TadpoleRepos", "TadpoleWorktrees", "TadpoleEnroll",
                "TadpoleSpace", "TadpoleCleanup", "TadpoleRemove", "TadpoleSettings", "TadpoleSetup", "TadpoleUI",
                .product(name: "Sparkle", package: "Sparkle"),
            ],
            path: "Sources/App",
            exclude: ["Main"],
            // Plain PNGs for the menu bar template and the in-app mark (docs/brand.md).
            // Not an asset catalog: `swift build` copies .xcassets without compiling it.
            // The full catalog and the AppIcon live in docs/brand/macos/ for item 6.1a.
            resources: [.process("Resources")]
        ),
        .executableTarget(
            name: "TadpoleMenuBar",
            dependencies: ["TadpoleApp", "TadpoleSettings", "TadpoleSetup"],
            path: "Sources/App/Main",
            // Sparkle.framework sits in Contents/Frameworks of the app (scripts/make-app-bundle.sh puts it there).
            linkerSettings: [.unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])]
        ),
        // Test-only helpers shared by the test targets (golden files, call log, fixtures). Not a product.
        .target(name: "TadpoleTestSupport", dependencies: ["TadpoleClient"], path: "Tests/TadpoleTestSupport"),
        // Item 0.3, reworked by 3.1: decodes the shared golden files in ../api/golden
        // with the real client models.
        .testTarget(
            name: "TadpoleAPITests",
            dependencies: ["TadpoleClient"],
            path: "Tests/TadpoleAPITests"
        ),
        .testTarget(
            name: "TadpoleClientTests",
            // TadpoleApp and TadpoleRepos: AppWiringTests drives AppModel end to end
            // against the golden-serving TestDaemon that lives in this target.
            dependencies: [
                "TadpoleClient", "TadpoleApp", "TadpoleRepos", "TadpoleWorktrees", "TadpoleEnroll",
                "TadpoleSpace", "TadpoleCleanup", "TadpoleRemove", "TadpoleSettings",
            ],
            path: "Tests/TadpoleClientTests"
        ),
        .testTarget(
            name: "TadpoleReposTests",
            dependencies: ["TadpoleRepos", "TadpoleClient", "TadpoleUI", "TadpoleTestSupport"],
            path: "Tests/TadpoleReposTests",
            exclude: ["Snapshots"]
        ),
        .testTarget(
            name: "TadpoleWorktreesTests",
            dependencies: ["TadpoleWorktrees", "TadpoleClient", "TadpoleUI"],
            path: "Tests/TadpoleWorktreesTests",
            exclude: ["Snapshots"]
        ),
        .testTarget(
            name: "TadpoleEnrollTests",
            dependencies: ["TadpoleEnroll", "TadpoleRepos", "TadpoleClient", "TadpoleUI", "TadpoleTestSupport"],
            path: "Tests/TadpoleEnrollTests"
        ),
        .testTarget(
            name: "TadpoleSpaceTests",
            dependencies: ["TadpoleSpace", "TadpoleRepos", "TadpoleClient", "TadpoleTestSupport"],
            path: "Tests/TadpoleSpaceTests"
        ),
        .testTarget(
            name: "TadpoleCleanupTests",
            dependencies: ["TadpoleCleanup", "TadpoleClient", "TadpoleUI", "TadpoleTestSupport"],
            path: "Tests/TadpoleCleanupTests"
        ),
        .testTarget(
            name: "TadpoleRemoveTests",
            dependencies: ["TadpoleRemove", "TadpoleEnroll", "TadpoleClient", "TadpoleUI", "TadpoleTestSupport"],
            path: "Tests/TadpoleRemoveTests"
        ),
        .testTarget(
            name: "TadpoleSettingsTests",
            dependencies: ["TadpoleSettings", "TadpoleClient", "TadpoleTestSupport"],
            path: "Tests/TadpoleSettingsTests"
        ),
        .testTarget(
            name: "TadpoleSetupTests",
            dependencies: ["TadpoleSetup", "TadpoleUI"],
            path: "Tests/TadpoleSetupTests",
            exclude: ["Fixtures"]
        ),
        .testTarget(
            name: "TadpoleUITests",
            dependencies: ["TadpoleUI", "TadpoleClient"],
            path: "Tests/TadpoleUITests"
        ),
        .testTarget(
            name: "TadpoleAppTests",
            // Repos and Cleanup: the window navigation tests feed AppModel fake sources.
            // Enroll, Remove, Settings and Sparkle: UpdateSafetyTests drives the removal models and Sparkle's user-driver
            // wrapper with fakes. No test builds the real update client (it would talk to the update address).
            dependencies: [
                "TadpoleApp", "TadpoleClient", "TadpoleRepos", "TadpoleCleanup", "TadpoleSpace", "TadpoleSetup", "TadpoleUI",
                "TadpoleEnroll", "TadpoleRemove", "TadpoleSettings", .product(name: "Sparkle", package: "Sparkle"),
            ],
            path: "Tests/TadpoleAppTests"
        ),
    ]
)
