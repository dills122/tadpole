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
    ]
)
