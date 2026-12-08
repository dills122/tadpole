// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "Treepool",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "TreepoolClient", targets: ["TreepoolClient"]),
        .library(name: "TreepoolRepos", targets: ["TreepoolRepos"]),
        .library(name: "TreepoolWorktrees", targets: ["TreepoolWorktrees"]),
        .library(name: "TreepoolEnroll", targets: ["TreepoolEnroll"]),
        .library(name: "TreepoolSpace", targets: ["TreepoolSpace"]),
        .library(name: "TreepoolCleanup", targets: ["TreepoolCleanup"]),
        .library(name: "TreepoolRemove", targets: ["TreepoolRemove"]),
        .library(name: "TreepoolSettings", targets: ["TreepoolSettings"]),
        .library(name: "TreepoolUI", targets: ["TreepoolUI"]),
        .library(name: "TreepoolApp", targets: ["TreepoolApp"]),
        .executable(name: "TreepoolMenuBar", targets: ["TreepoolMenuBar"]),
    ],
    targets: [
        // Item 3.1: models, daemon client and launch agent registration (no UI).
        .target(name: "TreepoolClient", path: "Sources/Client"),
        // Item 3.2: All repositories view and its presentation model.
        .target(name: "TreepoolRepos", dependencies: ["TreepoolClient", "TreepoolUI"], path: "Sources/Repos"),
        // Item 3.3: repository and worktree view and its presentation model.
        .target(name: "TreepoolWorktrees", dependencies: ["TreepoolClient", "TreepoolRepos", "TreepoolUI"], path: "Sources/Worktrees"),
        // Item 3.4: enroll, pause, resume, remove dialogs and honest launcher coverage wording.
        .target(name: "TreepoolEnroll", dependencies: ["TreepoolClient", "TreepoolRepos", "TreepoolUI"], path: "Sources/Enroll"),
        // Item 4.6: space screen (ignored bytes by directory, package manager detection).
        .target(name: "TreepoolSpace", dependencies: ["TreepoolClient", "TreepoolRepos", "TreepoolUI"], path: "Sources/Space"),
        // Item 4.6: cleanup screen over cleanup.candidates and cleanup.remove.
        .target(name: "TreepoolCleanup", dependencies: ["TreepoolClient", "TreepoolRepos", "TreepoolUI"], path: "Sources/Cleanup"),
        // Item 5.5: removal screens, the single-worktree flow and the separate force flow.
        .target(name: "TreepoolRemove", dependencies: ["TreepoolClient", "TreepoolRepos", "TreepoolEnroll", "TreepoolUI"], path: "Sources/Remove"),
        // Item 3.5: settings and attention (low space, inactivity, paused, service and shim guidance).
        .target(name: "TreepoolSettings", dependencies: ["TreepoolClient", "TreepoolRepos", "TreepoolUI"], path: "Sources/Settings"),
        // Item UI-0: type styles, spacing, status chips, empty state and banner shared by every
        // screen (docs/design/app-ui.md 4.3 and 4.4). Reads the daemon enums, owns no state.
        .target(name: "TreepoolUI", dependencies: ["TreepoolClient"], path: "Sources/UI"),
        // Item 3.1: SwiftUI views and the app model. Main/ is the executable below.
        .target(
            name: "TreepoolApp",
            dependencies: [
                "TreepoolClient", "TreepoolRepos", "TreepoolWorktrees", "TreepoolEnroll",
                "TreepoolSpace", "TreepoolCleanup", "TreepoolRemove", "TreepoolSettings", "TreepoolUI",
            ],
            path: "Sources/App",
            exclude: ["Main"],
            // Plain PNGs for the menu bar template and the in-app mark (docs/brand.md).
            // Not an asset catalog: `swift build` copies .xcassets without compiling it.
            // The full catalog and the AppIcon live in docs/brand/macos/ for item 6.1a.
            resources: [.process("Resources")]
        ),
        .executableTarget(
            name: "TreepoolMenuBar",
            dependencies: ["TreepoolApp"],
            path: "Sources/App/Main"
        ),
        // Item 0.3, reworked by 3.1: decodes the shared golden files in ../api/golden
        // with the real client models.
        .testTarget(
            name: "TreepoolAPITests",
            dependencies: ["TreepoolClient"],
            path: "Tests/TreepoolAPITests"
        ),
        .testTarget(
            name: "TreepoolClientTests",
            // TreepoolApp and TreepoolRepos: AppWiringTests drives AppModel end to end
            // against the golden-serving TestDaemon that lives in this target.
            dependencies: [
                "TreepoolClient", "TreepoolApp", "TreepoolRepos", "TreepoolWorktrees", "TreepoolEnroll",
                "TreepoolSpace", "TreepoolCleanup", "TreepoolRemove", "TreepoolSettings",
            ],
            path: "Tests/TreepoolClientTests"
        ),
        .testTarget(
            name: "TreepoolReposTests",
            dependencies: ["TreepoolRepos", "TreepoolClient", "TreepoolUI"],
            path: "Tests/TreepoolReposTests",
            exclude: ["Snapshots"]
        ),
        .testTarget(
            name: "TreepoolWorktreesTests",
            dependencies: ["TreepoolWorktrees", "TreepoolClient", "TreepoolUI"],
            path: "Tests/TreepoolWorktreesTests",
            exclude: ["Snapshots"]
        ),
        .testTarget(
            name: "TreepoolEnrollTests",
            dependencies: ["TreepoolEnroll", "TreepoolRepos", "TreepoolClient", "TreepoolUI"],
            path: "Tests/TreepoolEnrollTests"
        ),
        .testTarget(
            name: "TreepoolSpaceTests",
            dependencies: ["TreepoolSpace", "TreepoolClient"],
            path: "Tests/TreepoolSpaceTests"
        ),
        .testTarget(
            name: "TreepoolCleanupTests",
            dependencies: ["TreepoolCleanup", "TreepoolClient", "TreepoolUI"],
            path: "Tests/TreepoolCleanupTests"
        ),
        .testTarget(
            name: "TreepoolRemoveTests",
            dependencies: ["TreepoolRemove", "TreepoolEnroll", "TreepoolClient", "TreepoolUI"],
            path: "Tests/TreepoolRemoveTests"
        ),
        .testTarget(
            name: "TreepoolSettingsTests",
            dependencies: ["TreepoolSettings", "TreepoolClient"],
            path: "Tests/TreepoolSettingsTests"
        ),
        .testTarget(
            name: "TreepoolUITests",
            dependencies: ["TreepoolUI", "TreepoolClient"],
            path: "Tests/TreepoolUITests"
        ),
        .testTarget(
            name: "TreepoolAppTests",
            // Repos and Cleanup: the window navigation tests feed AppModel fake sources.
            dependencies: ["TreepoolApp", "TreepoolClient", "TreepoolRepos", "TreepoolCleanup", "TreepoolUI"],
            path: "Tests/TreepoolAppTests"
        ),
    ]
)
