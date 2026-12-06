// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "Treepool",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "TreepoolApp", targets: ["TreepoolApp"]),
    ],
    targets: [
        .target(name: "TreepoolApp"),
        // Item 0.3: decodes the shared golden files in ../api/golden. Item 3.1 will
        // replace the test-local models with the generated client models.
        .testTarget(name: "TreepoolAPITests", path: "Tests/TreepoolAPITests"),
    ]
)
