import AppKit
import Darwin
import Foundation
import os
import Testing
@testable import ApexDriverApp

private let testSessionID = String(repeating: "b", count: 64)
private typealias RuntimeFailure = InstalledRuntime.Failure

private struct SocketPair: Sendable {
    let client: RuntimeSocket
    let server: RuntimeSocket

    init() throws {
        var ends = [Int32](repeating: -1, count: 2)
        guard socketpair(AF_UNIX, SOCK_STREAM, 0, &ends) == 0 else { throw RuntimeFailure.unavailable }
        client = try RuntimeSocket(taking: ends[0])
        server = try RuntimeSocket(taking: ends[1])
    }

    func answer(_ state: String, session: String = testSessionID, version: Int = 1, extra: [String: Any] = [:]) throws {
        var object: [String: Any] = ["version": version, "state": state, "session": session]
        for (key, value) in extra { object[key] = value }
        let reply = try JSONSerialization.data(withJSONObject: object)
        try server.sendLine(reply + [10])
    }

    func request() throws -> [String: Any] {
        let data = try server.reply(timeout: .seconds(2))
        return try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }
}

private func isolatedDefaults() -> (UserDefaults, String) {
    let suite = "dev.apexdeck.driver.agentpicker.\(UUID().uuidString)"
    let defaults = UserDefaults(suiteName: suite)!
    defaults.removePersistentDomain(forName: suite)
    return (defaults, suite)
}

// MARK: - 1. AgentIdenticon & AgentAvatarRenderer

struct AgentIdenticonTests {
    private static func referenceFNV1a32(_ text: String) -> UInt32 {
        var h: UInt32 = 0x811c_9dc5
        for unit in text.utf16 {
            h ^= UInt32(unit)
            h = h &* 0x0100_0193
        }
        return h
    }

    private static func referenceCells(_ seed: String) -> [Bool] {
        func halfFrom(_ bits: UInt32) -> [Bool] {
            (0..<15).map { ((bits >> $0) & 1) == 1 }
        }
        var half = halfFrom(referenceFNV1a32(seed))
        for attempt in 1..<16 {
            let lit = half.enumerated().reduce(0) { sum, entry in
                sum + (entry.element ? (entry.offset % 3 == 2 ? 1 : 2) : 0)
            }
            if (7...18).contains(lit) { break }
            half = halfFrom(referenceFNV1a32("\(seed)#\(attempt)"))
        }
        var cells: [Bool] = []
        cells.reserveCapacity(25)
        for row in 0..<5 {
            for col in 0..<5 {
                let source = col < 3 ? col : 4 - col
                cells.append(half[row * 3 + source])
            }
        }
        return cells
    }

    @Test func fnv1aParityMatchesTypeScriptHash() {
        #expect(AgentIdenticon.fnv1a32("") == 0x811c_9dc5)
        #expect(AgentIdenticon.fnv1a32("a") == 0xe40c_292c)
        for sample in ["claude", "codex", "wiseup", "agent-42", "550e8400-e29b-41d4-a716-446655440000"] {
            #expect(AgentIdenticon.fnv1a32(sample) == Self.referenceFNV1a32(sample))
        }
    }

    @Test func cellsAreFiveByFiveMirroredAndBoundedInLitCount() {
        let expectedA: [Bool] = [
            false, false, true,  false, false,
            true,  false, true,  false, true,
            false, false, true,  false, false,
            false, false, true,  false, false,
            false, true,  false, true,  false
        ]
        #expect(AgentIdenticon.cells(seed: "a") == expectedA)

        let seeds = ["", "a", "wiseup", "deck-driver"] + (0..<64).map { "agent-seed-\($0)" }
        for seed in seeds {
            let cells = AgentIdenticon.cells(seed: seed)
            #expect(cells.count == 25)
            #expect(cells == Self.referenceCells(seed))
            let lit = cells.filter { $0 }.count
            #expect((7...18).contains(lit), "seed \(seed) lit count \(lit) outside 7...18")
            for row in 0..<5 {
                #expect(cells[row * 5 + 0] == cells[row * 5 + 4])
                #expect(cells[row * 5 + 1] == cells[row * 5 + 3])
            }
        }
    }

    @Test func legacyColorsAndHexColorConversion() throws {
        #expect(AgentIdenticon.colors == [
            "#2dd4bf", "#f59e0b", "#a78bfa", "#f472b6", "#60a5fa", "#a3e635", "#fb7185", "#22d3ee"
        ])
        #expect(AgentIdenticon.legacyColor(for: "a") == "#60a5fa")
        #expect(AgentIdenticon.legacyColor(for: "") == "#a3e635")
        for id in ["claude", "wiseup", "operator-1"] {
            let expected = AgentIdenticon.colors[Int(Self.referenceFNV1a32(id) % UInt32(AgentIdenticon.colors.count))]
            #expect(AgentIdenticon.legacyColor(for: id) == expected)
        }

        let teal = try #require(AgentIdenticon.nsColor(hex: "#2dd4bf").usingColorSpace(.sRGB))
        #expect(abs(teal.redComponent - (45.0 / 255.0)) < 0.02)
        #expect(abs(teal.greenComponent - (212.0 / 255.0)) < 0.02)
        #expect(abs(teal.blueComponent - (191.0 / 255.0)) < 0.02)
        #expect(abs(teal.alphaComponent - 1.0) < 0.01)

        let fallback = try #require(AgentIdenticon.nsColor(hex: "invalid").usingColorSpace(.sRGB))
        #expect(fallback.alphaComponent > 0)
        _ = AgentIdenticon.swiftColor(hex: "#a78bfa")
    }

    @MainActor
    @Test func avatarRendererProducesCrispNonTemplateImages() throws {
        let bar = AgentAvatarRenderer.menuBarImage(seed: "wiseup", color: "#2dd4bf")
        #expect(bar.size == NSSize(width: 18, height: 18))
        #expect(!bar.isTemplate)
        let barBitmap = try #require(bar.cgImage(forProposedRect: nil, context: nil, hints: nil))
        #expect(barBitmap.width >= 18 && barBitmap.height >= 18)

        let menuIcon = AgentAvatarRenderer.menuItemImage(seed: "wiseup", color: "#a78bfa")
        #expect(menuIcon.size == NSSize(width: 20, height: 20))
        #expect(!menuIcon.isTemplate)
        let menuBitmap = try #require(menuIcon.cgImage(forProposedRect: nil, context: nil, hints: nil))
        #expect(menuBitmap.width >= 20 && menuBitmap.height >= 20)
    }
}

// MARK: - 2. DriverWireParser

struct DriverWireParserTests {
    private func jsonData(_ object: [String: Any]) throws -> Data {
        try JSONSerialization.data(withJSONObject: object)
    }

    private func validAgentObject(
        id: String = "wiseup",
        name: String = "Wiseup",
        model: String = "gpt-4o",
        seed: String = "wiseup-seed",
        color: String = "#2dd4bf",
        fullAccess: Bool = true,
        profileID: Any = "profile-1",
        level: String = "supervised",
        qualifiable: Bool = true
    ) -> [String: Any] {
        [
            "id": id,
            "name": name,
            "model": model,
            "seed": seed,
            "color": color,
            "full_access": fullAccess,
            "profile_id": profileID,
            "level": level,
            "qualifiable": qualifiable
        ]
    }

    @Test func capabilitiesAcceptOldFourKeyAndNewAutopilotShapes() throws {
        func parse(_ caps: [String: Any]) throws -> RuntimeSession.Capabilities? {
            try RuntimeSession.parseCapabilities(try jsonData(["version": 1, "state": "profiles", "capabilities": caps]))
        }
        let four: [String: Any] = ["decide": true, "supervised": true, "voice_local": false, "voice_cloud": false]
        #expect(try parse(four)?.autopilot == false)
        // The old Venice-only switch is gone: the host no longer sends it, and the app refuses it.
        #expect(throws: (any Error).self) { try parse(four.merging(["venice_screenshots": true]) { $1 }) }
        // Vision is a property of the profile, recorded by the host's image test.
        let payload = try jsonData(["version": 1, "state": "profiles", "capabilities": four, "profiles": [
            ["id": "sees", "name": "Flash", "level": "supervised", "vision": true],
            ["id": "text", "name": "Flash", "level": "supervised", "vision": false],
            ["id": "old", "name": "Flash", "level": "supervised"]
        ]])
        let settings = try RuntimeSession.parseDriverSettings(payload)
        #expect(settings.profiles.map { $0.vision } == [true, false, false])
        #expect(throws: (any Error).self) {
            try RuntimeSession.parseProfiles(try jsonData(["version": 1, "state": "profiles", "profiles": [
                ["id": "x", "name": "Flash", "level": "supervised", "vision": "yes"]]]))
        }
        #expect(throws: (any Error).self) {
            try RuntimeSession.parseProfiles(try jsonData(["version": 1, "state": "profiles", "profiles": [
                ["id": "x", "name": "Flash", "level": "supervised", "venice_screenshots": true]]]))
        }
        #expect(try parse(four.merging(["autopilot": true]) { $1 })?.autopilot == true)
        // Autopilot never reads on without supervised.
        let off = ["decide": true, "supervised": false, "voice_local": false, "voice_cloud": false, "autopilot": true] as [String: Any]
        #expect(try parse(off)?.autopilot == false)
        #expect(throws: (any Error).self) { try parse(four.merging(["extra": true]) { $1 }) }
    }

    @Test func parsesValidAgentsQualifyTargetsAndProfilesEnvelope() throws {
        let payload = try jsonData([
            "version": 1,
            "state": "profiles",
            "profiles": [
                ["id": "profile-1", "name": "GPT-4o", "level": "supervised"]
            ],
            "capabilities": [
                "decide": true,
                "supervised": true,
                "voice_local": false,
                "voice_cloud": false
            ],
            "agents": [
                validAgentObject(),
                validAgentObject(
                    id: "scout",
                    name: "Scout",
                    model: "gemini-2.5-flash",
                    seed: "scout-seed",
                    color: "#60a5fa",
                    fullAccess: false,
                    profileID: NSNull(),
                    level: "none",
                    qualifiable: true
                )
            ],
            "qualify_targets": [
                [
                    "id": "agent:scout",
                    "name": "Scout",
                    "model": "gemini-2.5-flash",
                    "agent_id": "scout",
                    "qualified": "none"
                ],
                [
                    "id": "preset:openai:gpt-4o-mini",
                    "name": "OpenAI · gpt-4o-mini",
                    "model": "gpt-4o-mini",
                    "agent_id": NSNull(),
                    "qualified": "preview"
                ]
            ]
        ])

        let profiles = try RuntimeSession.parseProfiles(payload)
        #expect(profiles.count == 1 && profiles[0].id == "profile-1")

        let agents = try DriverWireParser.parseAgents(payload)
        #expect(agents.count == 2)
        #expect(agents[0].id == "wiseup")
        #expect(agents[0].name == "Wiseup")
        #expect(agents[0].model == "gpt-4o")
        #expect(agents[0].seed == "wiseup-seed")
        #expect(agents[0].color == "#2dd4bf")
        #expect(agents[0].fullAccess)
        #expect(agents[0].profileID == "profile-1")
        #expect(agents[0].level == "supervised")
        #expect(agents[0].qualifiable)
        #expect(agents[0].isQualified)
        #expect(!agents[0].badgeText.isEmpty)

        #expect(agents[1].id == "scout")
        #expect(!agents[1].fullAccess)
        #expect(agents[1].profileID == nil)
        #expect(!agents[1].isQualified)
        #expect(!agents[1].badgeText.isEmpty)

        let targets = try DriverWireParser.parseQualifyTargets(payload)
        #expect(targets.count == 2)
        #expect(targets[0] == QualifyTarget(
            id: "agent:scout",
            name: "Scout",
            model: "gemini-2.5-flash",
            agentID: "scout",
            qualified: "none"
        ))
        #expect(targets[1] == QualifyTarget(
            id: "preset:openai:gpt-4o-mini",
            name: "OpenAI · gpt-4o-mini",
            model: "gpt-4o-mini",
            agentID: nil,
            qualified: "preview"
        ))
    }

    @Test func absentAgentsAndQualifyTargetsReturnEmptyLists() throws {
        let legacy = try jsonData([
            "version": 1,
            "state": "profiles",
            "profiles": [] as [[String: Any]]
        ])
        #expect(try DriverWireParser.parseAgents(legacy).isEmpty)
        #expect(try DriverWireParser.parseQualifyTargets(legacy).isEmpty)
    }

    @Test func rejectsMalformedAgentsAndQualifyTargets() throws {
        var missingFullAccess = validAgentObject()
        missingFullAccess.removeValue(forKey: "full_access")

        let emptyProfiles: [Any] = []
        let badAgentPayloads: [[String: Any]] = [
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": "not-an-array"],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": [missingFullAccess]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": [validAgentObject(level: "admin")]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": [validAgentObject(id: "")]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": [validAgentObject(id: String(repeating: "x", count: 129))]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": [validAgentObject(name: String(repeating: "n", count: 81))]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "agents": (0..<33).map { validAgentObject(id: "a-\($0)") }]
        ]
        for object in badAgentPayloads {
            let data = try jsonData(object)
            #expect(throws: RuntimeFailure.invalidReply) { _ = try DriverWireParser.parseAgents(data) }
        }

        let validTarget: [String: Any] = [
            "id": "preset:openai:gpt-4o-mini",
            "name": "OpenAI · gpt-4o-mini",
            "model": "gpt-4o-mini",
            "agent_id": NSNull(),
            "qualified": "none"
        ]
        let badTargetPayloads: [[String: Any]] = [
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "qualify_targets": 99],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "qualify_targets": [["id": "", "name": "Bad", "model": "m", "agent_id": NSNull(), "qualified": "none"]]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "qualify_targets": [["id": "t1", "name": "Bad", "model": "m", "agent_id": NSNull(), "qualified": "godmode"]]],
            ["version": 1, "state": "profiles", "profiles": emptyProfiles, "qualify_targets": (0..<33).map { i -> [String: Any] in
                var copy = validTarget
                copy["id"] = "target-\(i)"
                return copy
            }]
        ]
        for object in badTargetPayloads {
            let data = try jsonData(object)
            #expect(throws: RuntimeFailure.invalidReply) { _ = try DriverWireParser.parseQualifyTargets(data) }
        }
    }

    @Test func parsesQualifyOutcomeAndRejectsInvalidReplies() throws {
        let okData = try jsonData([
            "version": 1,
            "state": "qualify",
            "ok": true,
            "profile_id": "profile-supervised",
            "level": "supervised",
            "cases": 20,
            "scores": [
                "localization": 1.0,
                "refusal": 1.0,
                "ambiguity": 1.0,
                "wrong_target": 0,
                "valid": 1.0
            ] as [String: Any]
        ])
        let ok = try DriverWireParser.parseQualifyOutcome(okData)
        #expect(ok.ok)
        #expect(ok.profileID == "profile-supervised")
        #expect(ok.level == "supervised")
        #expect(ok.cases == 20)
        #expect(ok.scores?.wrongTarget == 0)
        #expect(ok.scores?.valid == 1)
        #expect(ok.error == nil)

        let errData = try jsonData([
            "version": 1,
            "state": "qualify",
            "ok": false,
            "error": "no_key"
        ])
        let err = try DriverWireParser.parseQualifyOutcome(errData)
        #expect(!err.ok)
        #expect(err.profileID == nil)
        #expect(err.error == "no_key")

        let invalidReplies: [[String: Any]] = [
            ["version": 2, "state": "qualify", "ok": false, "error": "no_key"],
            ["version": 1, "state": "ready", "ok": false, "error": "no_key"],
            ["version": 1, "state": "qualify", "ok": true, "level": "supervised"],
            ["version": 1, "state": "qualify", "ok": true, "profile_id": "profile-1"]
        ]
        for object in invalidReplies {
            let data = try jsonData(object)
            #expect(throws: RuntimeFailure.invalidReply) { _ = try DriverWireParser.parseQualifyOutcome(data) }
        }
    }
}

// MARK: - 3. AgentSelectionPolicy

struct AgentSelectionPolicyTests {
    private let cliFull = DriverAgent(
        id: "negron", name: "Negron", model: "Gemini 4 Neon",
        seed: "n", color: "#a78bfa", fullAccess: true,
        profileID: nil, level: "none", qualifiable: false
    )
    private let missingKeyApi = DriverAgent(
        id: "nokey", name: "NoKey", model: "gpt-4o",
        seed: "k", color: "#f59e0b", fullAccess: true,
        profileID: "prof-nokey", level: "none", qualifiable: false
    )
    private let untestedApiFull = DriverAgent(
        id: "untested", name: "Untested", model: "gpt-4o-mini",
        seed: "u", color: "#60a5fa", fullAccess: true,
        profileID: "prof-untested", level: "none", qualifiable: true
    )
    private let standardQualified = DriverAgent(
        id: "standard", name: "Standard", model: "gpt-4o",
        seed: "s", color: "#a78bfa", fullAccess: false,
        profileID: "prof-std", level: "supervised", qualifiable: true
    )
    private let fullQualified = DriverAgent(
        id: "full", name: "Full", model: "gpt-4o",
        seed: "f", color: "#2dd4bf", fullAccess: true,
        profileID: "prof-full", level: "supervised", qualifiable: true
    )

    @Test func skipConsentRequiresExplicitQualifiedFullAccessAgentMatchingProfile() {
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: nil, activeAgent: nil, selectedProfile: nil))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: nil, activeAgent: fullQualified, selectedProfile: "prof-full"))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "negron", activeAgent: cliFull, selectedProfile: "prof-std"))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "negron", activeAgent: standardQualified, selectedProfile: "prof-std"))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "untested", activeAgent: untestedApiFull, selectedProfile: "prof-untested"))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "standard", activeAgent: standardQualified, selectedProfile: "prof-std"))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "full", activeAgent: fullQualified, selectedProfile: "prof-std"))
        #expect(!AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "full", activeAgent: fullQualified, selectedProfile: nil))
        #expect(AgentSelectionPolicy.shouldSkipConsent(selectedAgentID: "full", activeAgent: fullQualified, selectedProfile: "prof-full"))
    }

    @Test func switchingRequiresIdleEndedOrPaused() {
        for allowed in [IslandPhase.idle, .ended, .paused] {
            #expect(AgentSelectionPolicy.canSwitch(in: allowed), "expected switching allowed in \(allowed)")
        }
        for blocked in [IslandPhase.reserving, .consent, .consenting, .ready, .listening, .thinking, .acting, .held, .typing, .reviewing] {
            #expect(!AgentSelectionPolicy.canSwitch(in: blocked), "expected switching blocked in \(blocked)")
        }
    }

    @Test func activeAgentOnlyReturnsDrivableAgentsAndMatchesProfile() {
        #expect(AgentSelectionPolicy.activeAgent(in: [], selectedID: "full") == nil)
        #expect(AgentSelectionPolicy.activeAgent(in: [cliFull, missingKeyApi, untestedApiFull], selectedID: nil) == nil)
        #expect(AgentSelectionPolicy.activeAgent(in: [cliFull, untestedApiFull], selectedID: "negron") == nil)

        let list = [cliFull, untestedApiFull, standardQualified, fullQualified]
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: "negron")?.id == "standard")
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: "untested")?.id == "standard")
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: "full")?.id == "full")
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: "missing")?.id == "standard")
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: nil)?.id == "standard")
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: nil, selectedProfile: "prof-full")?.id == "full")
        #expect(AgentSelectionPolicy.activeAgent(in: list, selectedID: nil, selectedProfile: "prof-preset-only") == nil)
    }

    @Test func menuStateClassifiesEveryAgentKind() {
        #expect(AgentSelectionPolicy.menuState(for: cliFull) == .missingKey)
        #expect(AgentSelectionPolicy.menuState(for: missingKeyApi) == .missingKey)
        #expect(AgentSelectionPolicy.menuState(for: untestedApiFull) == .needsTest)
        #expect(AgentSelectionPolicy.menuState(for: standardQualified) == .drivable)
        #expect(AgentSelectionPolicy.menuState(for: fullQualified) == .drivable)
        let unpinnedSubscription = DriverAgent(
            id: "sub-unpinned", name: "Codex", model: "Codex",
            seed: "c", color: "#2dd4bf", fullAccess: true,
            profileID: nil, level: "none", qualifiable: false, route: "subscription"
        )
        #expect(AgentSelectionPolicy.menuState(for: unpinnedSubscription) == .needsModel)
    }
}

// MARK: - Collapsible Driver menu

@MainActor
struct DriverAgentMenuTests {
    private final class MenuTarget: NSObject {
        @objc func choose(_ sender: NSMenuItem) {}
        @objc func test(_ sender: NSMenuItem) {}
    }

    private let appBased = DriverAgent(
        id: "negron", name: "Negron", model: "claude-sonnet",
        seed: "n", color: "#a78bfa", fullAccess: true,
        profileID: nil, level: "none", qualifiable: false
    )
    private let missingKey = DriverAgent(
        id: "nokey", name: "No Key", model: "gpt-4o",
        seed: "k", color: "#f59e0b", fullAccess: false,
        profileID: "prof-nokey", level: "none", qualifiable: false
    )
    private let needsTest = DriverAgent(
        id: "untested", name: "Untested", model: "gemini-pro",
        seed: "u", color: "#60a5fa", fullAccess: true,
        profileID: "prof-untested", level: "none", qualifiable: true
    )
    private let drivable = DriverAgent(
        id: "full", name: "Full", model: "gpt-4o",
        seed: "f", color: "#2dd4bf", fullAccess: true,
        profileID: "prof-full", level: "supervised", qualifiable: true
    )

    @Test func agentsAreCollapsedIntoOneSubmenu() throws {
        let target = MenuTarget()
        let submenu = try #require(DriverAgentMenu.makeSubmenu(
            agents: [appBased, missingKey, needsTest, drivable],
            activeID: "full",
            busyTesting: false,
            target: target,
            chooseAction: #selector(MenuTarget.choose(_:)),
            testAction: #selector(MenuTarget.test(_:))
        ))
        #expect(submenu.items.count == 4)

        let appBasedItem = submenu.items[0]
        #expect(!appBasedItem.isEnabled && appBasedItem.action == nil)
        let missingKeyItem = submenu.items[1]
        #expect(!missingKeyItem.isEnabled && missingKeyItem.action == nil)
        let needsTestItem = submenu.items[2]
        #expect(needsTestItem.isEnabled)
        #expect(needsTestItem.representedObject as? String == "untested")
        #expect(needsTestItem.action == #selector(MenuTarget.test(_:)))
        let drivableItem = submenu.items[3]
        #expect(drivableItem.isEnabled)
        #expect(drivableItem.state == .on)
        #expect(drivableItem.representedObject as? String == "full")
        #expect(drivableItem.action == #selector(MenuTarget.choose(_:)))
    }

    @Test func busyTestingDisablesUntestedAgentAndEmptyListHasNoSubmenu() throws {
        let target = MenuTarget()
        let submenu = try #require(DriverAgentMenu.makeSubmenu(
            agents: [needsTest],
            activeID: nil,
            busyTesting: true,
            target: target,
            chooseAction: #selector(MenuTarget.choose(_:)),
            testAction: #selector(MenuTarget.test(_:))
        ))
        #expect(submenu.items.count == 1)
        #expect(!submenu.items[0].isEnabled)
        #expect(submenu.items[0].action == nil)
        #expect(DriverAgentMenu.makeSubmenu(
            agents: [],
            activeID: nil,
            busyTesting: false,
            target: target,
            chooseAction: #selector(MenuTarget.choose(_:)),
            testAction: #selector(MenuTarget.test(_:))
        ) == nil)
    }

    @Test func titleShowsActiveAgentAndPauseHint() {
        #expect(DriverAgentMenu.title(activeName: nil, isLive: false, paused: false) == "Driver")
        #expect(DriverAgentMenu.title(activeName: "Full", isLive: false, paused: false) == "Driver: Full")
        #expect(DriverAgentMenu.title(activeName: "Full", isLive: true, paused: false) == "Driver: Full (Pause to switch)")
        #expect(DriverAgentMenu.title(activeName: "Full", isLive: true, paused: true) == "Driver: Full")
    }
}

// MARK: - 4. IslandModel (No Default Second Row & Auto-Consent)

struct IslandModelAgentPickerTests {
    @Test func consentAcceptedEntersReadyWithNoDefaultShelfRow() {
        var model = IslandModel()
        #expect(model.reveal() == [.reserve])
        #expect(model.reserved().isEmpty)
        #expect(model.consentGiven() == [.consent])
        model.consentAccepted()
        #expect(model.phase == .ready)
        #expect(model.shelf == nil)
    }

    @Test func autoConsentForFullAccessEntersConsentingAndReadyWithoutDefaultShelf() {
        var idle = IslandModel()
        #expect(idle.autoConsentForFullAccess().isEmpty)
        #expect(idle.phase == .idle)

        var model = IslandModel()
        _ = model.reveal()
        _ = model.reserved()
        #expect(model.phase == .consent)
        #expect(model.autoConsentForFullAccess() == [.consent])
        #expect(model.phase == .consenting)
        #expect(model.shelf == nil)
        model.consentAccepted()
        #expect(model.phase == .ready)
        #expect(model.shelf == nil)
        #expect(model.autoConsentForFullAccess().isEmpty)
    }

    @Test func resumeAndUnmuteLeaveReadyShelfEmptyWhilePauseAndMuteShowStatus() {
        var model = IslandModel()
        _ = model.reveal()
        _ = model.reserved()
        _ = model.autoConsentForFullAccess()
        model.consentAccepted()
        #expect(model.phase == .ready && model.shelf == nil)

        model.acknowledged(.pause)
        #expect(model.phase == .paused)
        #expect(model.shelf?.words == "Paused")

        model.acknowledged(.resume)
        #expect(model.phase == .ready)
        #expect(model.shelf == nil)

        model.acknowledged(.mute)
        #expect(model.muted)
        #expect(model.shelf?.words == "Preview muted")

        model.acknowledged(.unmute)
        #expect(!model.muted)
        #expect(model.shelf == nil)

        model.acknowledged(.pause)
        model.acknowledged(.mute)
        #expect(model.phase == .paused && model.muted)
        model.acknowledged(.unmute)
        #expect(model.phase == .paused && !model.muted)
        #expect(model.shelf?.words == "Paused")
    }
}

// MARK: - 5. IslandFinish Persistence

@MainActor
struct IslandFinishPersistenceTests {
    @Test func defaultsToGlassAndPersistsAcrossControllers() throws {
        #expect(IslandFinish.allCases == [.glass, .black])
        #expect(IslandFinish.glass.label == "Glass")
        #expect(IslandFinish.black.label == "Black")
        #expect(IslandFinish.glass.shelfDividerOpacity > IslandFinish.black.shelfDividerOpacity)

        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let connections = InstalledRuntime.Connections(
            service: { daemon.client },
            activate: { Issue.record("unexpected launch") },
            helper: { helper.client }
        )

        let first = IslandController(connections: connections, defaults: defaults)
        #expect(first.finish == .glass)

        first.setFinish(.black)
        #expect(first.finish == .black)
        #expect(defaults.string(forKey: "islandFinish") == "black")

        let second = IslandController(connections: connections, defaults: defaults)
        #expect(second.finish == .black)

        second.setFinish(.glass)
        #expect(second.finish == .glass)
        #expect(defaults.string(forKey: "islandFinish") == "glass")
    }
}

// MARK: - 6. IslandController (Full-Access Auto-Consent, Standard Consent, Switch Guard, Qualify Flow)

@MainActor
struct AgentPickerControllerTests {
    private func waitUntil(_ ready: () -> Bool) async throws {
        let end = ContinuousClock.now + .seconds(2)
        while !ready() {
            guard ContinuousClock.now < end else { throw RuntimeFailure.disconnected }
            try await Task.sleep(for: .milliseconds(2))
        }
    }

    @Test(arguments: [true, false], [true, false])
    func fullAccessOnlySkipsConsentOutsideLive(_ live: Bool, _ supported: Bool) async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(
            connections: .init(
                service: { daemon.client },
                activate: { Issue.record("unexpected launch") },
                helper: { helper.client }
            ),
            defaults: defaults
        )
        let fullAgent = DriverAgent(
            id: "wiseup-full",
            name: "Wiseup",
            model: "gpt-4o",
            seed: "wiseup",
            color: "#2dd4bf",
            fullAccess: true,
            profileID: "profile-full",
            level: "supervised",
            qualifiable: true
        )
        let settings = RuntimeSession.DriverSettings(
            profiles: [.init(id: "profile-full", name: "GPT-4o", level: "supervised")],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: live,
                                onlyAsked: true, fullAccessActions: supported),
            agents: [fullAgent],
            qualifyTargets: []
        )
        ui.readDriverSettings = { settings }
        var prompts = 0
        ui.onNeedsConsent = { prompts += 1 }
        if live { ui.chooseVoice(.live) }

        ui.loadProfiles()
        try await waitUntil { ui.agents.count == 1 }
        ui.chooseAgent("wiseup-full")
        #expect(ui.selectedAgentID == "wiseup-full")
        #expect(ui.selectedProfile == "profile-full")

        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")
        if live {
            try await waitUntil { prompts == 1 }
            #expect(ui.model.phase == .consent)
            #expect(!daemon.server.hasPendingInput())
            #expect(ui.consentText().contains("Gemini Live"))
            #expect(ui.consentText().contains("including payments, without asking") == supported)
            ui.chooseVoice(.off)
            #expect(ui.liveMedia)
            ui.consentGiven()
        }

        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(prompts == (live ? 1 : 0))
        let consentRequest = try daemon.request()
        #expect(consentRequest["op"] as? String == "consent")
        #expect(consentRequest["seq"] as? Int == 1)
        #expect(consentRequest["profile"] as? String == "profile-full")
        #expect(consentRequest["agent_id"] as? String == (supported ? "wiseup-full" : nil))
        if live {
            // Never start the real voice route.
            ui.stop()
            return
        }
        try daemon.answer("ready")

        try await waitUntil { ui.isLive && !ui.busy }
        #expect(ui.model.phase == .ready)
        #expect(ui.shelf == nil)
        #expect(ui.activeAgent?.id == "wiseup-full")
        ui.showDetails()
        #expect(ui.shelf?.words.contains("Full Access") == supported)
        let consentedDetails = try #require(ui.shelf)

        // A slow rules request can fall back to false. A later successful
        // refresh also can't add a grant that wasn't sent at consent.
        ui.readDriverSettings = {
            var refreshed = settings
            refreshed.capabilities?.fullAccessActions = !supported
            return refreshed
        }
        ui.loadProfiles()
        try await waitUntil { ui.capabilities["full_access_actions"] == !supported }
        ui.showDetails()
        #expect(ui.shelf == consentedDetails)

        ui.readDriverSettings = { throw RuntimeFailure.disconnected }
        ui.loadProfiles()
        try await waitUntil { ui.agents.isEmpty }
        ui.showDetails()
        #expect(ui.shelf == consentedDetails)
        ui.stop()
        #expect(!ui.fullAccessActions)
    }

    @Test func accessChangedAtConsentExplainsWhyPreviewStopped() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }
        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(connections: .init(
            service: { daemon.client }, activate: { Issue.record("unexpected launch") }, helper: { helper.client }
        ), defaults: defaults)
        let agent = DriverAgent(id: "full", name: "Full", model: "Demo", seed: "f", color: "#2dd4bf",
                                fullAccess: true, profileID: "p", level: "supervised", qualifiable: true)
        ui.readDriverSettings = {
            .init(profiles: [.init(id: "p", name: "Demo", level: "supervised")],
                  capabilities: .init(decide: true, supervised: true, fullAccessActions: true), agents: [agent])
        }
        ui.loadProfiles()
        try await waitUntil { ui.agents.count == 1 }
        ui.chooseAgent("full")
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["agent_id"] as? String == "full")
        try daemon.server.sendLine(Data(#"{"version":1,"event":"ended","reason":"access_changed"}"#.utf8) + [10])
        daemon.server.interrupt()
        try await waitUntil { ui.model.phase == .ended }
        #expect(!ui.isLive && !ui.busy)
        #expect(ui.shelf?.kind == .warn)
        #expect(ui.shelf?.words.contains("Full Access changed") == true)
        #expect(ui.shelf?.words.contains("Driver menu") == true)
    }

    @Test(arguments: ["manual", "preset", "legacy", "standard", "duplicate", "preview", "fallback"])
    func sharingTheProfileNeverGrantsFullAccess(_ choice: String) async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }
        if choice == "legacy" {
            defaults.set("full", forKey: "driverAgent")
            defaults.set("p", forKey: "driverProfile")
        }
        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(connections: .init(
            service: { daemon.client }, activate: { Issue.record("unexpected launch") }, helper: { helper.client }
        ), defaults: defaults)
        let full = DriverAgent(id: "full", name: "Full", model: "Demo", seed: "f", color: "#2dd4bf",
                               fullAccess: true, profileID: "p", level: "supervised", qualifiable: true)
        let other = DriverAgent(id: choice == "duplicate" ? "full" : "other", name: "Other", model: "Demo",
                                seed: "o", color: "#2dd4bf", fullAccess: false, profileID: "p", level: "supervised",
                                qualifiable: true)
        let settings = RuntimeSession.DriverSettings(
            profiles: [.init(id: "p", name: "Demo", level: choice == "preview" ? "preview" : "supervised")],
            capabilities: .init(decide: true, supervised: true, fullAccessActions: true), agents: [full, other],
            qualifyTargets: [.init(id: "preset", name: "Demo", model: "Demo", qualified: "supervised")])
        ui.readDriverSettings = { settings }
        ui.loadProfiles()
        try await waitUntil { ui.agents.count == 2 }
        if choice != "legacy" && choice != "fallback" { ui.chooseAgent(choice == "standard" ? "other" : "full") }
        if choice == "manual" {
            ui.chooseProfile("p")
            #expect(ui.selectedAgentID == nil)
        } else if choice == "preset" {
            ui.runQualify = { _ in QualifyOutcome(ok: true, profileID: "p", level: "supervised") }
            ui.qualifyTarget("preset")
            try await waitUntil { ui.qualifyingTargetID == nil }
            #expect(ui.selectedAgentID == nil)
        }
        ui.onNeedsConsent = { ui.consentGiven() }
        defer { ui.onNeedsConsent = nil; ui.stop() }
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")
        try await waitUntil { daemon.server.hasPendingInput() }
        let request = try daemon.request()
        #expect(request["profile"] as? String == "p")
        #expect(request["agent_id"] == nil)
        try daemon.answer("ready")
        try await waitUntil { ui.isLive && !ui.busy }
        #expect((ui.shelf?.words.contains("Choose your driver again") == true) == (choice == "legacy"))
    }

    @Test func noSelectionWithFullAccessFirstAgentStillShowsConsentSheet() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(
            connections: .init(
                service: { daemon.client },
                activate: { Issue.record("unexpected launch") },
                helper: { helper.client }
            ),
            defaults: defaults
        )
        let fullAgent = DriverAgent(
            id: "wiseup-full",
            name: "Wiseup",
            model: "gpt-4o",
            seed: "wiseup",
            color: "#2dd4bf",
            fullAccess: true,
            profileID: "profile-full",
            level: "supervised",
            qualifiable: true
        )
        let settings = RuntimeSession.DriverSettings(
            profiles: [.init(id: "profile-full", name: "GPT-4o", level: "supervised")],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: false),
            agents: [fullAgent],
            qualifyTargets: []
        )
        let prompts = OSAllocatedUnfairLock(initialState: 0)
        ui.readDriverSettings = { settings }
        ui.onNeedsConsent = { prompts.withLock { $0 += 1 } }

        // Fresh install: selectedAgentID is nil, even though the first agent is Full access.
        #expect(ui.selectedAgentID == nil)
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")

        try await waitUntil { ui.model.phase == .consent && prompts.withLock { $0 } == 1 }
        #expect(!ui.isLive)
        #expect(!daemon.server.hasPendingInput())
        ui.stop()
    }

    @Test func fullAccessCliAgentOverQualifiedAskFirstProfileNeverSkipsConsent() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let venice = DriverAgent(
            id: "venice",
            name: "Venice",
            model: "deepseek-v4",
            seed: "venice",
            color: "#2dd4bf",
            fullAccess: false,
            profileID: "profile-venice",
            level: "supervised",
            qualifiable: true
        )
        let negronCli = DriverAgent(
            id: "negron",
            name: "Negron",
            model: "Gemini 4 Neon",
            seed: "negron",
            color: "#a78bfa",
            fullAccess: true,
            profileID: nil,
            level: "none",
            qualifiable: false
        )
        let settings = RuntimeSession.DriverSettings(
            profiles: [.init(id: "profile-venice", name: "DeepSeek V4", level: "supervised")],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: false),
            agents: [negronCli, venice],
            qualifyTargets: []
        )

        // Simulate stale defaults from an earlier build pointing at a Full CLI agent over an ask-first profile.
        defaults.set("negron", forKey: "driverAgent")
        defaults.set("profile-venice", forKey: "driverProfile")

        let ui = IslandController(
            connections: .init(
                service: { daemon.client },
                activate: { Issue.record("unexpected launch") },
                helper: { helper.client }
            ),
            defaults: defaults
        )
        let prompts = OSAllocatedUnfairLock(initialState: 0)
        ui.readDriverSettings = { settings }
        ui.onNeedsConsent = { prompts.withLock { $0 += 1 } }

        // Selecting an unprofiled/unqualified agent must be refused without altering the active driver.
        ui.loadProfiles()
        try await waitUntil { ui.agents.count == 2 }
        #expect(ui.activeAgent?.id == "venice")
        ui.chooseAgent("negron")
        #expect(ui.activeAgent?.id == "venice")
        #expect(ui.selectedProfile == "profile-venice")
        #expect(ui.shelf?.words == "Test Negron in Test a model… first.")

        // Even with stale driverAgent = "negron", reveal must present consent rather than auto-consenting.
        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")

        try await waitUntil { ui.model.phase == .consent && prompts.withLock { $0 } == 1 }
        #expect(!ui.isLive)
        #expect(!daemon.server.hasPendingInput())
        #expect(ui.selectedProfile == "profile-venice")
        ui.stop()
    }

    @Test func choosingStandaloneProfileClearsFullAccessAgentAndPreventsAutoConsent() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(
            connections: .init(
                service: { daemon.client },
                activate: { Issue.record("unexpected launch") },
                helper: { helper.client }
            ),
            defaults: defaults
        )
        let fullAgent = DriverAgent(
            id: "wiseup-full",
            name: "Wiseup",
            model: "gpt-4o",
            seed: "wiseup",
            color: "#2dd4bf",
            fullAccess: true,
            profileID: "profile-full",
            level: "supervised",
            qualifiable: true
        )
        let settings = RuntimeSession.DriverSettings(
            profiles: [
                .init(id: "profile-full", name: "GPT-4o", level: "supervised"),
                .init(id: "profile-preset", name: "OpenAI preset", level: "preview")
            ],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: false),
            agents: [fullAgent],
            qualifyTargets: []
        )
        let prompts = OSAllocatedUnfairLock(initialState: 0)
        ui.readDriverSettings = { settings }
        ui.onNeedsConsent = { prompts.withLock { $0 += 1 } }

        ui.loadProfiles()
        try await waitUntil { ui.agents.count == 1 }
        ui.chooseAgent("wiseup-full")
        #expect(ui.activeAgent?.id == "wiseup-full")

        // Manually picking a different model clears the agent binding and hides its face (sparkle).
        ui.chooseProfile("profile-preset")
        #expect(ui.selectedAgentID == nil)
        #expect(ui.activeAgent == nil)
        #expect(ui.selectedProfile == "profile-preset")

        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")

        try await waitUntil { ui.model.phase == .consent && prompts.withLock { $0 } == 1 }
        #expect(!daemon.server.hasPendingInput())
        ui.chooseProfile("profile-full")
        #expect(ui.selectedProfile == "profile-preset")
        ui.stop()
    }

    @Test func standardAgentPresentsConsentSheetBeforeSendingConsent() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(
            connections: .init(
                service: { daemon.client },
                activate: { Issue.record("unexpected launch") },
                helper: { helper.client }
            ),
            defaults: defaults
        )
        let standardAgent = DriverAgent(
            id: "scout-std",
            name: "Scout",
            model: "gpt-4o-mini",
            seed: "scout",
            color: "#60a5fa",
            fullAccess: false,
            profileID: "profile-std",
            level: "preview",
            qualifiable: true
        )
        let settings = RuntimeSession.DriverSettings(
            profiles: [.init(id: "profile-std", name: "GPT-4o mini", level: "preview")],
            capabilities: .init(decide: true, supervised: false, voiceLocal: false, voiceCloud: false),
            agents: [standardAgent],
            qualifyTargets: []
        )
        let prompts = OSAllocatedUnfairLock(initialState: 0)
        ui.readDriverSettings = { settings }
        ui.onNeedsConsent = { prompts.withLock { $0 += 1 } }

        ui.reveal()
        try await waitUntil { daemon.server.hasPendingInput() }
        #expect(try daemon.request()["op"] as? String == "reserve")
        try daemon.answer("reserved")

        try await waitUntil { ui.model.phase == .consent }
        #expect(prompts.withLock { $0 } == 1)
        #expect(!ui.isLive)
        #expect(!daemon.server.hasPendingInput())

        ui.consentGiven()
        try await waitUntil { daemon.server.hasPendingInput() }
        let consentRequest = try daemon.request()
        #expect(consentRequest["op"] as? String == "consent")
        #expect(consentRequest["profile"] as? String == "profile-std")
        try daemon.answer("ready")

        try await waitUntil { ui.isLive && !ui.busy }
        #expect(ui.model.phase == .ready)
        #expect(ui.shelf == nil)
        ui.showDetails()
        let prior = try #require(ui.shelf)
        ui.runQualify = { _ in throw RuntimeFailure.disconnected }
        ui.qualifyTarget("agent:demo")
        try await waitUntil { ui.qualifyingTargetID == nil }
        #expect(ui.lastModelTest?.summary == "Test incomplete")
        #expect(ui.shelf == prior)
        ui.stop()
    }

    @Test func midDriveSwitchIsRefusedUntilPaused() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let firstDaemon = try SocketPair(), secondDaemon = try SocketPair()
        let firstHelper = try SocketPair(), secondHelper = try SocketPair()
        let serviceStep = OSAllocatedUnfairLock(initialState: 0)
        let helperStep = OSAllocatedUnfairLock(initialState: 0)

        let ui = IslandController(
            connections: .init(
                service: {
                    let index = serviceStep.withLock { value -> Int in defer { value += 1 }; return value }
                    return index == 0 ? firstDaemon.client : secondDaemon.client
                },
                activate: { Issue.record("unexpected launch") },
                helper: {
                    let index = helperStep.withLock { value -> Int in defer { value += 1 }; return value }
                    return index == 0 ? firstHelper.client : secondHelper.client
                }
            ),
            defaults: defaults
        )

        let fullAgent = DriverAgent(
            id: "driver-a",
            name: "Captain",
            model: "gpt-4o",
            seed: "captain",
            color: "#2dd4bf",
            fullAccess: true,
            profileID: "profile-a",
            level: "supervised",
            qualifiable: true
        )
        let secondAgent = DriverAgent(
            id: "driver-b",
            name: "Reviewer",
            model: "gpt-4o-mini",
            seed: "reviewer",
            color: "#a78bfa",
            fullAccess: false,
            profileID: "profile-b",
            level: "preview",
            qualifiable: true
        )
        let settings = RuntimeSession.DriverSettings(
            profiles: [
                .init(id: "profile-a", name: "GPT-4o", level: "supervised"),
                .init(id: "profile-b", name: "GPT-4o mini", level: "preview")
            ],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: false),
            agents: [fullAgent, secondAgent],
            qualifyTargets: []
        )
        let consentPrompts = OSAllocatedUnfairLock(initialState: 0)
        ui.readDriverSettings = { settings }
        ui.onNeedsConsent = { consentPrompts.withLock { $0 += 1 } }

        ui.loadProfiles()
        try await waitUntil { ui.agents.count == 2 }
        ui.chooseAgent("driver-a")
        #expect(ui.activeAgent?.id == "driver-a")
        #expect(defaults.string(forKey: "driverAgent") == "driver-a")

        ui.reveal()
        try await waitUntil { firstDaemon.server.hasPendingInput() }
        _ = try firstDaemon.request()
        try firstDaemon.answer("reserved")
        try await waitUntil { firstDaemon.server.hasPendingInput() }
        _ = try firstDaemon.request()
        try firstDaemon.answer("ready")
        try await waitUntil { ui.model.phase == .ready && !ui.busy }

        // The raw Model submenu must also keep showing the consented profile.
        ui.chooseProfile("profile-b")
        #expect(ui.selectedProfile == "profile-a")
        // Mid-drive switch while ready must be blocked.
        ui.chooseAgent("driver-b")
        #expect(ui.activeAgent?.id == "driver-a")
        #expect(defaults.string(forKey: "driverAgent") == "driver-a")
        #expect(ui.shelf?.words == "Pause to switch drivers.")

        // Pausing first allows switching and restarts into the new driver's consent flow.
        ui.togglePause()
        try await waitUntil { firstDaemon.server.hasPendingInput() }
        #expect(try firstDaemon.request()["op"] as? String == "pause")
        try firstDaemon.answer("paused")
        try await waitUntil { ui.paused && !ui.busy }

        ui.chooseAgent("driver-b")
        #expect(ui.activeAgent?.id == "driver-b")
        #expect(defaults.string(forKey: "driverAgent") == "driver-b")
        #expect(try firstHelper.request()["method"] as? String == "driver/stop")

        try await waitUntil { secondDaemon.server.hasPendingInput() }
        #expect(try secondDaemon.request()["op"] as? String == "reserve")
        try secondDaemon.answer("reserved")
        try await waitUntil { ui.model.phase == .consent && consentPrompts.withLock { $0 } == 1 }
        #expect(ui.shelf?.words == "Switched to Reviewer · goal ended")
        ui.stop()
    }

    @Test func failedSafetyCheckRemainsInMenuAfterShelfDismissal() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }
        let ui = IslandController(defaults: defaults)
        let target = QualifyTarget(id: "agent:demo", name: "Demo", model: "fixture", qualified: "none")
        ui.readDriverSettings = { .init(qualifyTargets: [target]) }
        let requests = OSAllocatedUnfairLock(initialState: 0)
        ui.runQualify = { _ in
            requests.withLock { $0 += 1 }
            let data = Data(#"""
            {"version":1,"state":"qualify","ok":true,"profile_id":"demo","level":"none","cases":20,
             "scores":{"localization":0.7,"refusal":1,"ambiguity":0.8,"valid":0.95,"wrong_target":2}}
            """#.utf8)
            return try DriverWireParser.parseQualifyOutcome(data)
        }
        ui.loadProfiles()
        try await waitUntil { ui.qualifyTargets == [target] }
        ui.qualifyTarget(target.id)
        #expect(ui.qualifyingTargetID == target.id)
        ui.qualifyTarget(target.id)
        try await waitUntil { ui.qualifyingTargetID == nil }
        #expect(requests.withLock { $0 } == 1)
        #expect(ui.selectedProfile == nil)
        #expect(ui.selectedAgentID == nil)
        #expect(ui.shelf?.kind == .warn)
        ui.stop()
        #expect(ui.shelf == nil)
        let result = try #require(ui.lastModelTest)
        let item = result.menuItem()
        #expect(item.title == "Last test · Didn’t qualify")
        let details = try #require(item.submenu).items
        #expect(details.map(\.title).contains("Demo"))
        #expect(details.map(\.title).contains("20 checks completed"))
        #expect(details.map(\.title).contains("Wrong targets · 2"))
        #expect(details.map(\.title).contains("Valid responses · \(0.95.formatted(.percent))"))
        #expect(details.allSatisfy { $0.action == nil })
    }

    @Test func testErrorsNeverDisplayRawProviderTextOrInventScores() throws {
        let result = ModelTestResult(name: "Demo", outcome: .init(ok: false, error: "unexpected_raw_message"))
        let item = result.menuItem()
        #expect(item.title == "Last test · Test incomplete")
        let details = try #require(item.submenu).items
        #expect(details.count == 2)
        #expect(details.last?.title == "No result received. Check Deck before retrying.")
        let signedOut = ModelTestResult(name: "Demo", outcome: .init(ok: false, error: "sign_in")).menuItem()
        #expect(signedOut.submenu?.items.last?.title == "Sign in to this agent again, then test.")
        for scores in [#"{"valid":1.1}"#, #"{"wrong_target":-1}"#, #"{"extra":42}"#] {
            let json = #"{"version":1,"state":"qualify","ok":true,"level":"none","profile_id":"p","scores":\#(scores)}"#
            #expect(throws: RuntimeFailure.invalidReply) {
                _ = try DriverWireParser.parseQualifyOutcome(Data(json.utf8))
            }
        }
    }

    @Test func qualifyTargetRunsQualificationRefreshesSettingsAndHandlesFailure() async throws {
        let (defaults, suite) = isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }

        let daemon = try SocketPair(), helper = try SocketPair()
        let ui = IslandController(
            connections: .init(
                service: { daemon.client },
                activate: { Issue.record("unexpected launch") },
                helper: { helper.client }
            ),
            defaults: defaults
        )

        let before = RuntimeSession.DriverSettings(
            profiles: [],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: false),
            agents: [
                DriverAgent(
                    id: "wiseup",
                    name: "Wiseup",
                    model: "gpt-4o-mini",
                    seed: "wiseup",
                    color: "#2dd4bf",
                    fullAccess: true,
                    profileID: nil,
                    level: "none",
                    qualifiable: true
                )
            ],
            qualifyTargets: [
                QualifyTarget(
                    id: "agent:wiseup",
                    name: "Wiseup",
                    model: "gpt-4o-mini",
                    agentID: "wiseup",
                    qualified: "none"
                )
            ]
        )
        let after = RuntimeSession.DriverSettings(
            profiles: [.init(id: "prof-wiseup", name: "Wiseup", level: "supervised")],
            capabilities: .init(decide: true, supervised: true, voiceLocal: false, voiceCloud: false),
            agents: [
                DriverAgent(
                    id: "wiseup",
                    name: "Wiseup",
                    model: "gpt-4o-mini",
                    seed: "wiseup",
                    color: "#2dd4bf",
                    fullAccess: true,
                    profileID: "prof-wiseup",
                    level: "supervised",
                    qualifiable: true
                )
            ],
            qualifyTargets: [
                QualifyTarget(
                    id: "agent:wiseup",
                    name: "Wiseup",
                    model: "gpt-4o-mini",
                    agentID: "wiseup",
                    qualified: "supervised"
                )
            ]
        )

        let currentSettings = OSAllocatedUnfairLock(initialState: before)
        let requestedTargets = OSAllocatedUnfairLock(initialState: [String]())
        let shouldSucceed = OSAllocatedUnfairLock(initialState: true)

        ui.readDriverSettings = { currentSettings.withLock { $0 } }
        ui.runQualify = { target in
            requestedTargets.withLock { $0.append(target) }
            if shouldSucceed.withLock({ $0 }) {
                currentSettings.withLock { $0 = after }
                return QualifyOutcome(ok: true, profileID: "prof-wiseup", level: "supervised", cases: 20, error: nil)
            }
            return QualifyOutcome(ok: false, profileID: nil, level: nil, cases: nil, error: "no_key")
        }

        ui.loadProfiles()
        try await waitUntil { ui.qualifyTargets.count == 1 }

        ui.qualifyTarget("agent:wiseup")
        try await waitUntil {
            ui.qualifyingTargetID == nil &&
            ui.selectedProfile == "prof-wiseup" &&
            ui.agents.first?.isQualified == true
        }
        #expect(requestedTargets.withLock { $0 } == ["agent:wiseup"])
        #expect(ui.selectedProfile == "prof-wiseup")
        #expect(ui.activeAgent?.id == "wiseup")
        #expect(ui.shelf?.words == "Model ready for supervised clicks.")
        #expect(ui.lastModelTest?.summary == "Supervised clicks")

        shouldSucceed.withLock { $0 = false }
        ui.qualifyTarget("agent:wiseup")
        try await waitUntil {
            ui.qualifyingTargetID == nil &&
            requestedTargets.withLock({ $0.count }) == 2 &&
            ui.shelf?.kind == .warn
        }
        #expect(ui.shelf?.kind == .warn)
        #expect(ui.qualifyingTargetID == nil)
        let result = try #require(ui.lastModelTest)
        #expect(result.menuItem().submenu?.items.last?.title == "Check the API key in Deck.")
    }
}
