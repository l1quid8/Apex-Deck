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
    static func main() throws {
        let key = Curve25519.Signing.PrivateKey()
        let phone = Array(key.publicKey.rawRepresentation)
        try write(JSONEncoder().encode(phone))
        let setup = try JSONDecoder().decode(Setup.self, from: read())
        guard setup.roots.phone == phone else { throw Exchange.Failure.invalid }
        let pins = try Exchange.Pins(domain: setup.domain, roots: setup.roots, ssh: setup.ssh)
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
        try start.accept(result, expected: expected)
        let saved = try JSONEncoder().encode(expected)
        let restored = try JSONDecoder().decode(Exchange.Expected.self, from: saved)
        let retry = try Exchange(pins: pins, greeting: read(), recovering: true)
        guard (try? retry.accept(result, expected: restored)) == nil else { throw Exchange.Failure.invalid }
        try write(retry.request)
        try retry.accept(read(), expected: restored)
    }
}
