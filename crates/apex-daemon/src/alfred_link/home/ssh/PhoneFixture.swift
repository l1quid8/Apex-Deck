// Compiled only by the macOS Rust test. A disposable in-memory signer
// replaces the system prompt and Keychain. Pipes replace the SSH stream.
import Foundation
import CryptoKit

@main enum PhoneFixture {
    typealias Exchange = AlfredHomeExchange
    struct Setup: Decodable {
        let domain: String
        let roots: Exchange.Roots
        let ssh: [UInt8]
    }
    static func read() throws -> Data {
        guard let line = readLine() else { throw Exchange.Failure.disconnected }
        return Data(line.utf8)
    }
    static func write(_ bytes: Data) throws {
        try FileHandle.standardOutput.write(contentsOf: bytes + [10])
    }
    static func checkCommands(_ setup: Setup) throws {
        let stable = try Exchange.Pins(domain: "apex-provenance-v1", roots: setup.roots, ssh: setup.ssh)
        let nightly = try Exchange.Pins(domain: "apex-provenance-nightly-v1", roots: setup.roots, ssh: setup.ssh)
        guard stable.command(for: .system) == "exec /usr/local/bin/apex-daemon alfred-home-ssh-v1",
              stable.command(for: .user) == #"exec "$HOME/.local/bin/apex-daemon" alfred-home-ssh-v1"#,
              nightly.command(for: .system) == "exec /usr/local/bin/apex-daemon-nightly alfred-home-ssh-v1",
              nightly.command(for: .user) == #"exec "$HOME/.local/bin/apex-daemon-nightly" alfred-home-ssh-v1"#,
              (try? Exchange.Pins(domain: "unknown", roots: setup.roots, ssh: setup.ssh)) == nil
        else { throw Exchange.Failure.invalid }
    }

    static func checkSaved(_ bytes: Data, pins: Exchange.Pins, result: Exchange.Accepted) throws {
        let stored = try Exchange.Saved(reading: bytes, pins: pins)
        guard case .confirmed(let reopened) = stored, reopened == result.receipt,
              try stored.confirming(result) == nil else { throw Exchange.Failure.invalid }

        let expected = result.receipt.expected
        let changed = Exchange.Expected(domain: expected.domain, kind: expected.kind, roots: expected.roots,
                                        fingerprint: expected.fingerprint, epoch: expected.epoch,
                                        revision: expected.revision ^ 1, agreement: expected.agreement)
        let other = try Exchange.Saved(reading: JSONEncoder().encode(changed), pins: pins)
        guard case .failure = Result(catching: { try other.confirming(result) })
        else { throw Exchange.Failure.invalid }

        let domain = pins.domain == "apex-provenance-v1" ? "apex-provenance-nightly-v1" : "apex-provenance-v1"
        let otherChannel = try Exchange.Pins(domain: domain, roots: pins.roots, ssh: pins.ssh)
        var ssh = pins.ssh
        ssh[0] ^= 1
        let otherSSH = try Exchange.Pins(domain: pins.domain, roots: pins.roots, ssh: ssh)
        let replacement = Curve25519.Signing.PrivateKey()
        let changedRoots = Exchange.Roots(alfred: pins.roots.alfred, home: pins.roots.home,
                                          phone: Array(replacement.publicKey.rawRepresentation),
                                          phone_endpoint: pins.roots.phone_endpoint)
        let otherPhone = try Exchange.Pins(domain: pins.domain, roots: changedRoots, ssh: pins.ssh)
        for otherPins in [otherChannel, otherSSH, otherPhone] {
            guard (try? Exchange.Saved(reading: bytes, pins: otherPins)) == nil else { throw Exchange.Failure.invalid }
        }

        guard var record = try JSONSerialization.jsonObject(with: bytes) as? [String: Any],
              var proof = record["receipt"] as? [String: Any],
              var legacy = try JSONSerialization.jsonObject(with: JSONEncoder().encode(expected)) as? [String: Any]
        else { throw Exchange.Failure.invalid }
        // A broken confirmed record must never decode as a pending decision.
        legacy["receipt"] = NSNull()
        var invalid = [Data(bytes.dropLast()), try JSONSerialization.data(withJSONObject: legacy)]
        record["expected"] = try JSONSerialization.jsonObject(with: JSONEncoder().encode(changed))
        invalid.append(try JSONSerialization.data(withJSONObject: record))
        record["expected"] = try JSONSerialization.jsonObject(with: JSONEncoder().encode(expected))
        proof["signature"] = Data(repeating: 0, count: 64).base64EncodedString()
        record["receipt"] = proof
        invalid.append(try JSONSerialization.data(withJSONObject: record))
        for data in invalid {
            guard (try? Exchange.Saved(reading: data, pins: pins)) == nil else { throw Exchange.Failure.invalid }
        }
    }

    static func main() throws {
        let key = Curve25519.Signing.PrivateKey()
        let phone = Array(key.publicKey.rawRepresentation)
        try write(JSONEncoder().encode(phone))
        let setup = try JSONDecoder().decode(Setup.self, from: read())
        guard setup.roots.phone == phone else { throw Exchange.Failure.invalid }
        try checkCommands(setup)
        let pins = try Exchange.Pins(domain: setup.domain, roots: setup.roots, ssh: setup.ssh)
        if CommandLine.arguments.dropFirst().first == "--ssh" {
            try write(JSONEncoder().encode(pins.command(for: .user)))
        }
        let greeting = try read()
        let start = try Exchange(pins: pins, greeting: greeting, recovering: false)
        try write(start.request)
        let offered = try read()
        let now = UInt64(Date().timeIntervalSince1970 * 1000)
        let intent = try start.intent(offered, now: now)
        let wrong = try Exchange(pins: pins, greeting: greeting, recovering: false)
        guard (try? wrong.intent(offered, now: now)) == nil,
              (try? start.intent(offered, now: now + Exchange.lifetime)) == nil
        else { throw Exchange.Failure.invalid }
        let (payload, expected) = try intent.decision()
        let approval = Exchange.Signed(payload: String(decoding: payload, as: UTF8.self),
                                      signature: try key.signature(for: payload).base64EncodedString())
        try write(JSONEncoder().encode(approval))
        let result = try read()
        let pending = try Exchange.Saved(reading: JSONEncoder().encode(expected), pins: pins)
        guard case .pending(let restored) = pending, restored == expected else { throw Exchange.Failure.invalid }
        let accepted = try start.accept(result, expected: restored)
        guard let saved = try pending.confirming(accepted) else { throw Exchange.Failure.invalid }
        try checkSaved(saved, pins: pins, result: accepted)

        // Simulate both sides of an interrupted update. A new SSH login must
        // recover the same receipt whether the original save reached disk or not.
        let confirmed = try Exchange.Saved(reading: saved, pins: pins)
        let retry = try Exchange(pins: pins, greeting: read(), recovering: true)
        guard (try? retry.accept(result, expected: restored)) == nil else { throw Exchange.Failure.invalid }
        try write(retry.request)
        let recovered = try retry.accept(read(), expected: confirmed.expected)
        guard recovered.receipt == accepted.receipt, try confirmed.confirming(recovered) == nil,
              let repaired = try pending.confirming(recovered) else { throw Exchange.Failure.invalid }
        try checkSaved(repaired, pins: pins, result: recovered)
    }
}
