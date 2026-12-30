import Foundation
import Testing

@testable import SkipperProtocol

/// The same files the Rust tests check, so both sides are held to one format.
private func fixture(_ name: String) throws -> Data {
    let root = URL(filePath: #filePath)
        .deletingLastPathComponent()  // SkipperProtocolTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // SkipperProtocol
        .deletingLastPathComponent()  // swift
        .deletingLastPathComponent()
    return try Data(contentsOf: root.appending(path: "crates/protocol/fixtures/\(name)"))
}

/// Swift leaves out missing values, while Rust writes them as null.
private func withoutNulls(_ value: Any) -> Any {
    if let object = value as? [String: Any] {
        return object.filter { !($0.value is NSNull) }.mapValues(withoutNulls)
    }
    if let array = value as? [Any] {
        return array.map(withoutNulls)
    }
    return value
}

/// Always the same text for the same values.
private func sorted(_ value: Any) throws -> String {
    let data = try JSONSerialization.data(
        withJSONObject: withoutNulls(value), options: [.sortedKeys])
    return String(decoding: data, as: UTF8.self)
}

private func checkRoundTrip<T: Codable>(_ type: T.Type, _ name: String) throws {
    let data = try fixture(name)
    let raw = try #require(try JSONSerialization.jsonObject(with: data) as? [Any])
    #expect(!raw.isEmpty)
    for example in raw {
        let json = try JSONSerialization.data(withJSONObject: example)
        let decoded = try JSONDecoder().decode(T.self, from: json)
        let encoded = try JSONSerialization.jsonObject(with: JSONEncoder().encode(decoded))
        #expect(try sorted(encoded) == sorted(example))
    }
}

@Test func clientMessages() throws {
    try checkRoundTrip(ClientMessage.self, "client-messages.json")
}

@Test func serverMessages() throws {
    try checkRoundTrip(ServerMessage.self, "server-messages.json")
}

@Test func pairingLink() throws {
    let fingerprint = String(repeating: "ab", count: 32)
    let text = "skipper://pair?address=[::1]:7420&fingerprint=\(fingerprint)&code=example-code"
    let link = try #require(PairingLink(text + "\n"))
    #expect(link.address == "[::1]:7420")
    #expect(link.fingerprint == fingerprint)
    #expect(link.code == "example-code")

    #expect(PairingLink("") == nil)
    #expect(PairingLink("https://pair?address=a:1") == nil)
    #expect(PairingLink(text.replacingOccurrences(of: "&code=example-code", with: "")) == nil)
    #expect(PairingLink(text.replacingOccurrences(of: "abab", with: "AB")) == nil)
    #expect(PairingLink(text + "&code=other") == nil)
}

@Test func signInTextIsFixed() {
    let text = signInText(
        challenge: "challenge", fingerprint: "fingerprint", deviceId: "device-1",
        protocolVersion: 1)
    #expect(text == "skipper-sign-in\nchallenge\nfingerprint\ndevice-1\n1")
}
