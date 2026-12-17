// swift-tools-version: 5.9
import PackageDescription
import Foundation

let package = Package(
  name: "ApexComputerSpike", platforms: [.macOS(.v13)],
  products: [
    .executable(name: "SpikeApp", targets: ["SpikeApp"]),
    .executable(name: "SpikeMCP", targets: ["SpikeMCP"]),
  ],
  targets: [
    .target(name: "SpikeCore"),
    .executableTarget(name: "SpikeApp", dependencies: ["SpikeCore"],
      linkerSettings: [.linkedFramework("ApplicationServices"), .linkedFramework("AppKit"),
        .linkedFramework("CoreFoundation"), .linkedFramework("CoreGraphics"),
        .linkedFramework("Security"), .linkedFramework("ScreenCaptureKit")]),
    .executableTarget(name: "SpikeMCP", dependencies: ["SpikeCore"]),
    .testTarget(name: "SpikeCoreTests", dependencies: ["SpikeCore"], exclude: ["Fixtures"]),
    .testTarget(name: "SpikeAppTests", dependencies: ["SpikeApp", "SpikeCore"]),
  ])
