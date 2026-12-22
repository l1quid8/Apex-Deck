import Foundation

struct DriverAgent: Equatable, Sendable, Identifiable {
    let id: String
    let name: String
    let model: String
    let seed: String
    let color: String
    let fullAccess: Bool
    let profileID: String?
    let level: String        // "supervised" | "preview" | "none"
    let qualifiable: Bool
    let route: String?       // "api" | "subscription" | nil

    init(
        id: String,
        name: String,
        model: String,
        seed: String,
        color: String,
        fullAccess: Bool,
        profileID: String? = nil,
        level: String,
        qualifiable: Bool,
        route: String? = nil
    ) {
        self.id = id
        self.name = name
        self.model = model
        self.seed = seed
        self.color = color
        self.fullAccess = fullAccess
        self.profileID = profileID
        self.level = level
        self.qualifiable = qualifiable
        self.route = route
    }

    var isQualified: Bool { level == "supervised" || level == "preview" }
    /// True only when this agent has a driving profile (API or subscription) that passed qualification.
    var canDrive: Bool { profileID != nil && isQualified }

    var badgeText: String {
        let capability: String?
        switch level {
        case "supervised":
            capability = "Supervised"
        case "preview":
            capability = "Preview"
        default:
            capability = qualifiable ? "Not qualified" : nil
        }
        if fullAccess {
            if let capability {
                return "Full access · \(capability)"
            }
            return "Full access"
        }
        return capability ?? "Standard"
    }
}

struct QualifyTarget: Equatable, Sendable, Identifiable {
    let id: String
    let name: String
    let model: String
    let agentID: String?
    let qualified: String    // "none" | "preview" | "supervised"
    let route: String?       // "api" | "subscription" | nil

    init(
        id: String,
        name: String,
        model: String,
        agentID: String? = nil,
        qualified: String,
        route: String? = nil
    ) {
        self.id = id
        self.name = name
        self.model = model
        self.agentID = agentID
        self.qualified = qualified
        self.route = route
    }
}

struct QualifyOutcome: Equatable, Sendable {
    let ok: Bool
    let profileID: String?
    let level: String?
    let cases: Int?
    let error: String?
    let scores: QualificationScores?

    init(
        ok: Bool,
        profileID: String? = nil,
        level: String? = nil,
        cases: Int? = nil,
        error: String? = nil,
        scores: QualificationScores? = nil
    ) {
        self.ok = ok
        self.profileID = profileID
        self.level = level
        self.cases = cases
        self.error = error
        self.scores = scores
    }
}

enum DriverWireParser {
    private typealias Failure = InstalledRuntime.Failure

    fileprivate static let maxPayloadBytes = 256 * 1024
    fileprivate static let maxItems = 32
    fileprivate static let maxIDChars = 128
    fileprivate static let maxLabelChars = 80
    fileprivate static let maxCases = 10_000
    fileprivate static let validLevels: Set<String> = ["none", "preview", "supervised"]
    fileprivate static let profilesTopKeys: Set<String> = [
        "version", "state", "profiles", "capabilities", "agents", "qualify_targets"
    ]
    fileprivate static let agentKeys: Set<String> = [
        "id", "name", "model", "seed", "color", "full_access", "profile_id", "level", "qualifiable", "route"
    ]
    fileprivate static let targetKeys: Set<String> = [
        "id", "name", "model", "agent_id", "qualified", "route"
    ]
    fileprivate static let outcomeKeys: Set<String> = [
        "version", "state", "ok", "profile_id", "level", "cases", "scores", "error"
    ]
    fileprivate static let scoreKeys: Set<String> = [
        "localization", "refusal", "ambiguity", "wrong_target", "valid"
    ]

    static func parseAgents(_ data: Data) throws -> [DriverAgent] {
        guard data.count <= maxPayloadBytes else { throw Failure.invalidReply }
        do {
            return try JSONDecoder().decode(AgentsEnvelope.self, from: data).agents
        } catch {
            throw Failure.invalidReply
        }
    }

    static func parseQualifyTargets(_ data: Data) throws -> [QualifyTarget] {
        guard data.count <= maxPayloadBytes else { throw Failure.invalidReply }
        do {
            return try JSONDecoder().decode(QualifyTargetsEnvelope.self, from: data).targets
        } catch {
            throw Failure.invalidReply
        }
    }

    static func parseQualifyOutcome(_ data: Data) throws -> QualifyOutcome {
        guard data.count <= maxPayloadBytes else { throw Failure.invalidReply }
        do {
            return try JSONDecoder().decode(WireQualifyOutcome.self, from: data).outcome
        } catch {
            throw Failure.invalidReply
        }
    }

    fileprivate static func hasControlCharacters(_ text: String) -> Bool {
        text.unicodeScalars.contains { scalar in
            scalar.value < 0x20 || (0x7F...0x9F).contains(scalar.value)
        }
    }

    fileprivate static func cleanString(_ raw: String, maxChars: Int) -> String? {
        guard !raw.isEmpty,
              raw.count <= maxChars,
              raw.utf8.count <= maxChars * 4,
              !hasControlCharacters(raw),
              !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return nil }
        return raw
    }

    fileprivate static func validHexColor(_ raw: String) -> String? {
        let bytes = Array(raw.utf8)
        guard bytes.count == 7, bytes[0] == UInt8(ascii: "#") else { return nil }
        for byte in bytes.dropFirst() {
            let isDigit = (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(byte)
            let isLower = (UInt8(ascii: "a")...UInt8(ascii: "f")).contains(byte)
            let isUpper = (UInt8(ascii: "A")...UInt8(ascii: "F")).contains(byte)
            if !isDigit && !isLower && !isUpper { return nil }
        }
        return raw
    }

    fileprivate static func validLevel(_ raw: String) -> String? {
        validLevels.contains(raw) ? raw : nil
    }
}

enum AgentSelectionPolicy {
    enum MenuEntryState: Equatable, Sendable {
        case missingKey
        case needsModel
        case needsTest
        case drivable
    }

    static func menuState(for agent: DriverAgent) -> MenuEntryState {
        if agent.profileID != nil && agent.isQualified { return .drivable }
        if agent.qualifiable { return .needsTest }
        return agent.route == "subscription" ? .needsModel : .missingKey
    }

    /// Returns the active drivable agent for the menu bar face. Never falls back
    /// to an unqualified agent, and never shows a mismatched face when a
    /// standalone model profile is selected.
    static func activeAgent(
        in agents: [DriverAgent],
        selectedID: String?,
        selectedProfile: String? = nil
    ) -> DriverAgent? {
        if let selectedID,
           let selected = agents.first(where: { $0.id == selectedID && $0.canDrive }) {
            return selected
        }
        if let selectedProfile, !selectedProfile.isEmpty {
            return agents.first(where: { $0.profileID == selectedProfile && $0.canDrive })
        }
        return agents.first(where: { $0.canDrive })
    }

    /// Switching is allowed only when idle, ended, or paused — never mid-driving.
    static func canSwitch(in phase: IslandPhase) -> Bool {
        switch phase {
        case .idle, .ended, .paused:
            return true
        case .reserving, .consent, .consenting, .ready, .listening, .thinking, .acting, .held, .typing, .reviewing:
            return false
        }
    }

    /// Full-access agents skip the blocking native consent sheet only when the
    /// user explicitly chose that agent, it is qualified to drive, and its
    /// profile is the exact profile that will be sent on the wire.
    static func shouldSkipConsent(
        selectedAgentID: String?,
        activeAgent: DriverAgent?,
        selectedProfile: String?
    ) -> Bool {
        guard let selectedAgentID,
              !selectedAgentID.isEmpty,
              let agent = activeAgent,
              agent.id == selectedAgentID,
              agent.fullAccess,
              agent.canDrive,
              let profileID = agent.profileID,
              profileID == selectedProfile
        else { return false }
        return true
    }
}

// MARK: - Strict Wire Decoding

private struct DriverKey: CodingKey {
    let stringValue: String
    var intValue: Int? { nil }

    init(name: String) { self.stringValue = name }
    init?(stringValue: String) { self.stringValue = stringValue }
    init?(intValue: Int) { nil }
}

private extension Decoder {
    func strictDriverContainer(allowed: Set<String>) throws -> KeyedDecodingContainer<DriverKey> {
        let container = try self.container(keyedBy: DriverKey.self)
        guard Set(container.allKeys.map(\.stringValue)).isSubset(of: allowed) else {
            throw InstalledRuntime.Failure.invalidReply
        }
        return container
    }
}

private extension KeyedDecodingContainer where K == DriverKey {
    func decodeOptionalNullable<T: Decodable>(_ type: T.Type, forKey key: DriverKey) throws -> T? {
        guard contains(key) else { return nil }
        if try decodeNil(forKey: key) { return nil }
        return try decode(T.self, forKey: key)
    }

    func validateOptionalProfilesHeader() throws {
        let versionKey = DriverKey(name: "version")
        if contains(versionKey) {
            guard try decode(Int.self, forKey: versionKey) == 1 else {
                throw InstalledRuntime.Failure.invalidReply
            }
        }
        let stateKey = DriverKey(name: "state")
        if contains(stateKey) {
            guard try decode(String.self, forKey: stateKey) == "profiles" else {
                throw InstalledRuntime.Failure.invalidReply
            }
        }
    }
}

private struct AgentsEnvelope: Decodable {
    let agents: [DriverAgent]

    init(from decoder: Decoder) throws {
        let c = try decoder.strictDriverContainer(allowed: DriverWireParser.profilesTopKeys)
        try c.validateOptionalProfilesHeader()
        let key = DriverKey(name: "agents")
        guard c.contains(key) else {
            agents = []
            return
        }
        let list = try c.decode([WireAgent].self, forKey: key)
        guard list.count <= DriverWireParser.maxItems else {
            throw InstalledRuntime.Failure.invalidReply
        }
        agents = list.map(\.agent)
    }
}

private struct QualifyTargetsEnvelope: Decodable {
    let targets: [QualifyTarget]

    init(from decoder: Decoder) throws {
        let c = try decoder.strictDriverContainer(allowed: DriverWireParser.profilesTopKeys)
        try c.validateOptionalProfilesHeader()
        let key = DriverKey(name: "qualify_targets")
        guard c.contains(key) else {
            targets = []
            return
        }
        let list = try c.decode([WireQualifyTarget].self, forKey: key)
        guard list.count <= DriverWireParser.maxItems else {
            throw InstalledRuntime.Failure.invalidReply
        }
        targets = list.map(\.target)
    }
}

private struct WireAgent: Decodable {
    let agent: DriverAgent

    init(from decoder: Decoder) throws {
        let c = try decoder.strictDriverContainer(allowed: DriverWireParser.agentKeys)
        let rawID = try c.decode(String.self, forKey: DriverKey(name: "id"))
        let rawName = try c.decode(String.self, forKey: DriverKey(name: "name"))
        let rawModel = try c.decode(String.self, forKey: DriverKey(name: "model"))
        let rawSeed = try c.decode(String.self, forKey: DriverKey(name: "seed"))
        let rawColor = try c.decode(String.self, forKey: DriverKey(name: "color"))
        let fullAccess = try c.decode(Bool.self, forKey: DriverKey(name: "full_access"))
        let rawProfileID = try c.decodeOptionalNullable(String.self, forKey: DriverKey(name: "profile_id"))
        let rawLevel = try c.decode(String.self, forKey: DriverKey(name: "level"))
        let qualifiable = try c.decode(Bool.self, forKey: DriverKey(name: "qualifiable"))
        let rawRoute = try c.decodeOptionalNullable(String.self, forKey: DriverKey(name: "route"))

        guard let id = DriverWireParser.cleanString(rawID, maxChars: DriverWireParser.maxIDChars),
              let name = DriverWireParser.cleanString(rawName, maxChars: DriverWireParser.maxLabelChars),
              let model = DriverWireParser.cleanString(rawModel, maxChars: DriverWireParser.maxLabelChars),
              let seed = DriverWireParser.cleanString(rawSeed, maxChars: DriverWireParser.maxIDChars),
              let color = DriverWireParser.validHexColor(rawColor),
              let level = DriverWireParser.validLevel(rawLevel)
        else {
            throw InstalledRuntime.Failure.invalidReply
        }

        let route: String?
        if let rawRoute {
            guard rawRoute == "api" || rawRoute == "subscription" else {
                throw InstalledRuntime.Failure.invalidReply
            }
            route = rawRoute
        } else {
            route = nil
        }

        let profileID: String?
        if let rawProfileID {
            guard let cleanProfileID = DriverWireParser.cleanString(rawProfileID, maxChars: DriverWireParser.maxIDChars) else {
                throw InstalledRuntime.Failure.invalidReply
            }
            profileID = cleanProfileID
        } else {
            profileID = nil
        }

        agent = DriverAgent(
            id: id,
            name: name,
            model: model,
            seed: seed,
            color: color,
            fullAccess: fullAccess,
            profileID: profileID,
            level: level,
            qualifiable: qualifiable,
            route: route
        )
    }
}

private struct WireQualifyTarget: Decodable {
    let target: QualifyTarget

    init(from decoder: Decoder) throws {
        let c = try decoder.strictDriverContainer(allowed: DriverWireParser.targetKeys)
        let rawID = try c.decode(String.self, forKey: DriverKey(name: "id"))
        let rawName = try c.decode(String.self, forKey: DriverKey(name: "name"))
        let rawModel = try c.decode(String.self, forKey: DriverKey(name: "model"))
        let rawAgentID = try c.decodeOptionalNullable(String.self, forKey: DriverKey(name: "agent_id"))
        let rawQualified = try c.decode(String.self, forKey: DriverKey(name: "qualified"))
        let rawRoute = try c.decodeOptionalNullable(String.self, forKey: DriverKey(name: "route"))

        guard let id = DriverWireParser.cleanString(rawID, maxChars: DriverWireParser.maxIDChars),
              let name = DriverWireParser.cleanString(rawName, maxChars: DriverWireParser.maxLabelChars),
              let model = DriverWireParser.cleanString(rawModel, maxChars: DriverWireParser.maxLabelChars),
              let qualified = DriverWireParser.validLevel(rawQualified)
        else {
            throw InstalledRuntime.Failure.invalidReply
        }

        let route: String?
        if let rawRoute {
            guard rawRoute == "api" || rawRoute == "subscription" else {
                throw InstalledRuntime.Failure.invalidReply
            }
            route = rawRoute
        } else {
            route = nil
        }

        let agentID: String?
        if let rawAgentID {
            guard let cleanAgentID = DriverWireParser.cleanString(rawAgentID, maxChars: DriverWireParser.maxIDChars) else {
                throw InstalledRuntime.Failure.invalidReply
            }
            agentID = cleanAgentID
        } else {
            agentID = nil
        }

        target = QualifyTarget(
            id: id,
            name: name,
            model: model,
            agentID: agentID,
            qualified: qualified,
            route: route
        )
    }
}

struct QualificationScores: Decodable, Equatable, Sendable {
    let localization, refusal, ambiguity, valid: Double?
    let wrongTarget: Int?

    init(from decoder: Decoder) throws {
        let c = try decoder.strictDriverContainer(allowed: DriverWireParser.scoreKeys)
        func ratio(_ key: String) throws -> Double? {
            guard let value = try c.decodeOptionalNullable(Double.self, forKey: DriverKey(name: key)) else { return nil }
            guard value.isFinite, (0.0...1.0).contains(value) else {
                throw InstalledRuntime.Failure.invalidReply
            }
            return value
        }
        localization = try ratio("localization")
        refusal = try ratio("refusal")
        ambiguity = try ratio("ambiguity")
        valid = try ratio("valid")
        wrongTarget = try c.decodeOptionalNullable(Int.self, forKey: DriverKey(name: "wrong_target"))
        if let wrongTarget, !(0...DriverWireParser.maxCases).contains(wrongTarget) {
            throw InstalledRuntime.Failure.invalidReply
        }
    }
}

private struct WireQualifyOutcome: Decodable {
    let outcome: QualifyOutcome

    init(from decoder: Decoder) throws {
        let c = try decoder.strictDriverContainer(allowed: DriverWireParser.outcomeKeys)
        let version = try c.decode(Int.self, forKey: DriverKey(name: "version"))
        let state = try c.decode(String.self, forKey: DriverKey(name: "state"))
        let ok = try c.decode(Bool.self, forKey: DriverKey(name: "ok"))
        guard version == 1, state == "qualify" else {
            throw InstalledRuntime.Failure.invalidReply
        }

        if ok {
            let errorKey = DriverKey(name: "error")
            if c.contains(errorKey), try !c.decodeNil(forKey: errorKey) {
                throw InstalledRuntime.Failure.invalidReply
            }
            let rawProfileID = try c.decode(String.self, forKey: DriverKey(name: "profile_id"))
            let rawLevel = try c.decode(String.self, forKey: DriverKey(name: "level"))
            guard let profileID = DriverWireParser.cleanString(rawProfileID, maxChars: DriverWireParser.maxIDChars),
                  let level = DriverWireParser.validLevel(rawLevel)
            else {
                throw InstalledRuntime.Failure.invalidReply
            }
            let cases = try c.decodeOptionalNullable(Int.self, forKey: DriverKey(name: "cases"))
            if let cases {
                guard (0...DriverWireParser.maxCases).contains(cases) else {
                    throw InstalledRuntime.Failure.invalidReply
                }
            }
            let scores = try c.decodeOptionalNullable(QualificationScores.self, forKey: DriverKey(name: "scores"))
            outcome = QualifyOutcome(ok: true, profileID: profileID, level: level, cases: cases, scores: scores)
        } else {
            for forbidden in ["profile_id", "level", "cases", "scores"] {
                let key = DriverKey(name: forbidden)
                if c.contains(key), try !c.decodeNil(forKey: key) {
                    throw InstalledRuntime.Failure.invalidReply
                }
            }
            let rawError = try c.decodeOptionalNullable(String.self, forKey: DriverKey(name: "error"))
            let error: String?
            if let rawError {
                guard let cleanError = DriverWireParser.cleanString(rawError, maxChars: DriverWireParser.maxIDChars) else {
                    throw InstalledRuntime.Failure.invalidReply
                }
                error = cleanError
            } else {
                error = nil
            }
            outcome = QualifyOutcome(ok: false, profileID: nil, level: nil, cases: nil, error: error)
        }
    }
}
