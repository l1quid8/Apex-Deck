// swift-tools-version: 6.0
import PackageDescription

// The runtime client lives in the `ApexDriverApp` library target so tests can
// link it without the AppKit entry point. The executable product of the same
// name is packaged separately as ApexDriver.app.
let package = Package(
    name: "ApexDriver",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "ApexDriverApp", targets: ["ApexDriverShell"])
    ],
    targets: [
        .target(name: "ApexDriverApp"),
        .executableTarget(name: "ApexDriverShell", dependencies: ["ApexDriverApp"]),
        .testTarget(name: "ApexDriverAppTests", dependencies: ["ApexDriverApp"])
    ]
)
