import CryptoKit
import Foundation

/// Native sign-in transcript. No names, buttons, roots, commands or signing
/// input are taken from a web page. The SSH exec adapter owns the stream.
struct AlfredHomeExchange {
    enum Failure: Error { case invalid, expired, disconnected }
    static let limit = 16 * 1024
    static let lifetime: UInt64 = 600_000

    struct Roots: Codable, Equatable {
        let alfred, home, phone, phone_endpoint: [UInt8]
    }

    enum Installation { case system, user }

    struct Pins: Equatable {
        private enum Channel: String {
            case stable = "apex-provenance-v1"
            case nightly = "apex-provenance-nightly-v1"
        }

        private let channel: Channel
        var domain: String { channel.rawValue }
        let roots: Roots
        let ssh: [UInt8]

        init(domain: String, roots: Roots, ssh: [UInt8]) throws {
            let keys = [roots.home, roots.phone, roots.phone_endpoint, ssh]
            guard let channel = Channel(rawValue: domain),
                  Set(keys).count == keys.count, keys.allSatisfy(validKey),
                  roots.alfred.count == 16, roots.alfred.contains(where: { $0 != 0 })
            else { throw Failure.invalid }
            self.channel = channel
            self.roots = roots
            self.ssh = ssh
        }

        var fingerprint: String { "SHA256:" + encoded(ssh) }

        // Match the selected VPS install exactly. Never search PATH or try another binary.
        func command(for installation: Installation) -> String {
            switch (channel, installation) {
            case (.stable, .system): return "exec /usr/local/bin/apex-daemon alfred-home-ssh-v1"
            case (.stable, .user): return #"exec "$HOME/.local/bin/apex-daemon" alfred-home-ssh-v1"#
            case (.nightly, .system): return "exec /usr/local/bin/apex-daemon-nightly alfred-home-ssh-v1"
            case (.nightly, .user): return #"exec "$HOME/.local/bin/apex-daemon-nightly" alfred-home-ssh-v1"#
            }
        }
    }

    struct Signed: Codable {
        let payload: String
        let signature: String
    }

    private struct Greeting: Codable { let server: [UInt8] }
    private struct Request: Codable { let client: [UInt8]; let operation: String }
    private struct Offer: Codable {
        let domain, kind: String
        let roots: Roots
        let check: Check
    }

    fileprivate struct Check: Codable {
        let fingerprint, session, epoch: [UInt8]
        let revision, issued: UInt64
        let nonce: [UInt8]
    }

    /// Only a verified offer creates this value. The Keychain signer accepts
    /// this type alone, never a byte string or a remotely supplied document.
    struct Intent: Encodable {
        let domain: String
        let roots: Roots
        fileprivate let check: Check
        let kind = "alfred.home.trust.v1"
        let action = "trust-as-home"
        let title = "Trust this machine?"
        let button = "Trust"
        let summary: String
        private enum CodingKeys: String, CodingKey {
            case domain, roots, check, kind, action, title, button, summary
        }

        fileprivate init(pins: Pins, check: Check) {
            self.domain = pins.domain
            self.roots = pins.roots
            self.check = check
            summary = "Make this server Alfred's home. Your shared chat and memory will be stored here.\n\nSSH key \(pins.fingerprint)\nDeck ID \(encoded(pins.roots.home))"
        }

        func requireFresh(now: UInt64) throws {
            guard check.issued > 0, now >= check.issued, now - check.issued < lifetime
            else { throw Failure.expired }
        }

        func decision() throws -> (Data, Expected) {
            let bytes = try JSONEncoder().encode(self)
            guard bytes.count <= 4096 else { throw Failure.invalid }
            return (bytes, Expected(domain: domain, kind: "alfred.home.accepted.v1",
                                    roots: roots, fingerprint: check.fingerprint,
                                    epoch: check.epoch, revision: check.revision,
                                    agreement: Array(SHA256.hash(data: bytes))))
        }
    }

    /// Saved in device-only storage before writing the approval to the stream.
    /// It cannot be used to authorize another enrollment.
    struct Expected: Codable, Equatable {
        let domain, kind: String
        let roots: Roots
        let fingerprint, epoch: [UInt8]
        let revision: UInt64
        let agreement: [UInt8]

        func validate(_ pins: Pins) throws {
            guard domain == pins.domain, kind == "alfred.home.accepted.v1",
                  roots == pins.roots, fingerprint == pins.ssh,
                  validKey(epoch), validKey(agreement)
            else { throw Failure.invalid }
        }
    }

    private struct ResultProof: Codable {
        let domain, kind: String
        let session: [UInt8]
        let receipt: Signed
    }

    private let pins: Pins
    private let session: [UInt8]
    private let recovering: Bool
    let request: Data

    init(pins: Pins, greeting: Data, recovering: Bool) throws {
        let server = try Self.decode(Greeting.self, greeting).server
        var rng = SystemRandomNumberGenerator()
        let client = (0..<32).map { _ in UInt8.random(in: .min ... .max, using: &rng) }
        guard validKey(server), validKey(client), client != server else { throw Failure.invalid }
        var input = Data("apex-deck/alfred-home-ssh/1\0".utf8)
        for bytes in [server, client, pins.ssh, pins.roots.home] { input.append(contentsOf: bytes) }
        let binding = Data(SHA256.hash(data: input))
        session = Array(SHA256.hash(data: binding))
        self.pins = pins
        self.recovering = recovering
        request = try JSONEncoder().encode(Request(client: client, operation: recovering ? "recover" : "adopt"))
    }

    func intent(_ frame: Data, now: UInt64) throws -> Intent {
        let offer = try verified(Offer.self, Self.decode(Signed.self, frame))
        guard !recovering, offer.domain == pins.domain, offer.kind == "alfred.home.offer.v1",
              offer.roots == pins.roots, offer.check.fingerprint == pins.ssh,
              offer.check.session == session, validKey(offer.check.epoch), validKey(offer.check.nonce)
        else { throw Failure.invalid }
        let intent = Intent(pins: pins, check: offer.check)
        try intent.requireFresh(now: now)
        return intent
    }

    func accept(_ frame: Data, expected: Expected) throws {
        try expected.validate(pins)
        let result = try verified(ResultProof.self, Self.decode(Signed.self, frame))
        guard result.domain == pins.domain, result.kind == "alfred.home.result.v1",
              result.session == session, try verified(Expected.self, result.receipt) == expected
        else { throw Failure.invalid }
    }

    private func verified<T: Codable>(_ type: T.Type, _ signed: Signed) throws -> T {
        let bytes = Data(signed.payload.utf8)
        guard bytes.count <= 4096, let signature = Data(base64Encoded: signed.signature),
              signature.count == 64,
              try Curve25519.Signing.PublicKey(rawRepresentation: Data(pins.roots.home))
                .isValidSignature(signature, for: bytes)
        else { throw Failure.invalid }
        return try Self.decode(type, bytes)
    }

    private static func decode<T: Codable>(_ type: T.Type, _ data: Data) throws -> T {
        guard !data.isEmpty, data.count < limit else { throw Failure.invalid }
        let decoded = try JSONDecoder().decode(type, from: data)
        // Codable otherwise silently ignores fields outside the signed schema.
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        let normalized = try JSONSerialization.data(withJSONObject: JSONSerialization.jsonObject(with: data),
                                                    options: [.sortedKeys, .withoutEscapingSlashes])
        guard try encoder.encode(decoded) == normalized else { throw Failure.invalid }
        return decoded
    }
}

private func validKey(_ bytes: [UInt8]) -> Bool {
    bytes.count == 32 && bytes.contains { $0 != 0 }
}

private func encoded(_ bytes: [UInt8]) -> String {
    Data(bytes).base64EncodedString().trimmingCharacters(in: CharacterSet(charactersIn: "="))
}
