import Carbon.HIToolbox
import Darwin
import Foundation
import Testing
@testable import ApexDriverApp

#if APEX_DRIVER_DEV
@Suite struct DriverBuildTests {
    let home = URL(fileURLWithPath: "/Users/me")

    @Test func devNamesOnlyDevPeersAndData() throws {
        #expect(DriverBuild.name == "ApexDriver Dev")
        #expect(InstalledRuntime.Peer.helper.rawValue == "dev.apexdeck.unified-computer-use.dev")
        #expect(InstalledRuntime.Peer.helper.executable.hasSuffix(
            "/Library/Application Support/Apex Unified Computer Use Dev/Unified Computer Use Dev.app/Contents/MacOS/SpikeApp"))
        #expect(try InstalledRuntime.serviceSocket(home: home).path
            == "/Users/me/Library/Application Support/Apex Deck Test Data/Dev-HMR/driver.sock")
        #expect(InstalledRuntime.helperSocket(home: home).path
            == "/Users/me/Library/Application Support/Apex Unified Computer Use Dev/control.sock")
        #expect(throws: InstalledRuntime.Failure.unavailable) { try InstalledRuntime.activate() }
    }

    @Test func devBackendIsTheOneInItsOwnCheckout() {
        func daemon(_ app: String) -> String { InstalledRuntime.devDaemon(app: URL(fileURLWithPath: app)) }
        #expect(daemon("/r/deck/target/driver-dev/ApexDriver Dev.app") == "/r/deck/target/debug/apex-daemon-dev")
        #expect(daemon("/Applications/ApexDriver Dev.app") == "")
        #expect(daemon("/r/deck/target/driver-dev/ApexDriver.app") == "")
        #expect(daemon("/r/deck/out/driver-dev/ApexDriver Dev.app") == "")
    }

    @Test func anotherProgramOnTheSocketIsRefused() throws {
        var ends: [Int32] = [-1, -1]
        #expect(socketpair(AF_UNIX, SOCK_STREAM, 0, &ends) == 0)
        defer { ends.forEach { close($0) } }
        for executable in ["", "/r/deck/target/debug/apex-daemon-dev"] {
            #expect(throws: InstalledRuntime.Failure.untrusted) {
                try InstalledRuntime.verifyDevDaemon(ends[0], executable: executable)
            }
        }
        // This process is the other end, so its own path is the one that passes.
        var buffer = [CChar](repeating: 0, count: 4096)
        #expect(proc_pidpath(getpid(), &buffer, UInt32(buffer.count)) > 0)
        let own = URL(fileURLWithPath: String(cString: buffer)).resolvingSymlinksInPath().path
        try InstalledRuntime.verifyDevDaemon(ends[0], executable: own)
        #expect(throws: InstalledRuntime.Failure.untrusted) { try InstalledRuntime.verify(ends[0], as: .helper) }
    }

    @Test func oneShortcutNeverOpensBothApps() {
        #expect(IslandShortcut.standard.modifiers == UInt32(controlKey | optionKey))
    }
}
#else
@Suite struct DriverBuildTests {
    @Test func theInstalledAppNamesOnlyInstalledPeers() {
        #expect(!DriverBuild.dev && DriverBuild.name == "ApexDriver")
        let root = "/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex Deck.app/Contents/Resources/"
        #expect(InstalledRuntime.Peer.service.rawValue == "apex-daemon")
        #expect(InstalledRuntime.Peer.service.executable == root + "bin/apex-daemon")
        #expect(InstalledRuntime.Peer.helper.rawValue == "dev.apexdeck.unified-computer-use")
        #expect(InstalledRuntime.Peer.helper.executable == root + "Unified Computer Use.app/Contents/MacOS/SpikeApp")
        #expect(InstalledRuntime.helperSocket(home: URL(fileURLWithPath: "/Users/me")).path
            == "/Users/me/Library/Application Support/Apex Unified Computer Use/control.sock")
    }
}
#endif
