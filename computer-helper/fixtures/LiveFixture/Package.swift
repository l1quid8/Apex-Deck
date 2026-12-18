// swift-tools-version: 5.9
import PackageDescription

// Standalone fixture app for ApexDriver Live verification (E01–E08, V04). Not part of the helper package.
let package = Package(
  name: "LiveFixture", platforms: [.macOS(.v13)],
  products: [.executable(name: "LiveFixture", targets: ["LiveFixture"])],
  targets: [
    .executableTarget(name: "LiveFixture", linkerSettings: [.linkedFramework("AppKit")])
  ])
