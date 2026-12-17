// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "ApexDriver",
    platforms: [.macOS(.v14)],
    targets: [
        .target(name: "ApexDriverApp"),
        .testTarget(name: "ApexDriverAppTests", dependencies: ["ApexDriverApp"])
    ]
)
