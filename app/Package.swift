// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "Treepool",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "TreepoolClient", targets: ["TreepoolClient"]),
        .library(name: "TreepoolApp", targets: ["TreepoolApp"]),
        .executable(name: "TreepoolMenuBar", targets: ["TreepoolMenuBar"]),
    ],
    targets: [
        // Item 3.1: models, daemon client and launch agent registration (no UI).
        .target(name: "TreepoolClient", path: "Sources/Client"),
        // Item 3.1: SwiftUI views and the app model. Main/ is the executable below.
        .target(
            name: "TreepoolApp",
            dependencies: ["TreepoolClient"],
            path: "Sources/App",
            exclude: ["Main"]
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
            dependencies: ["TreepoolClient"],
            path: "Tests/TreepoolClientTests"
        ),
        .testTarget(
            name: "TreepoolAppTests",
            dependencies: ["TreepoolApp", "TreepoolClient"],
            path: "Tests/TreepoolAppTests"
        ),
    ]
)
