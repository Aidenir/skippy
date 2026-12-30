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

@Test func terminalFramesAreFixed() {
    // The Rust tests have the same examples.
    let examples: [(TerminalFrame, [UInt8])] = [
        (
            .output(
                TerminalOutput(
                    channel: 258, position: 259, reset: false, bytes: Data("\u{1b}[0m".utf8))),
            [1, 0, 0, 1, 2, 0, 0, 0, 0, 0, 0, 1, 3, 0x1b, 0x5b, 0x30, 0x6d]
        ),
        (
            .output(TerminalOutput(channel: 258, position: 0, reset: true, bytes: Data())),
            [2, 0, 0, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0]
        ),
        (
            .input(channel: 258, bytes: Data("ls\n".utf8)),
            [3, 0, 0, 1, 2, 0x6c, 0x73, 0x0a]
        ),
    ]
    for (frame, bytes) in examples {
        #expect(frame.encoded() == Data(bytes))
        #expect(TerminalFrame(Data(bytes)) == frame)
    }
    let bad: [[UInt8]] = [[], [3, 0, 0, 1], [1, 0, 0, 1, 2, 0], [4, 0, 0, 1, 2, 0x6c]]
    for bytes in bad {
        #expect(TerminalFrame(Data(bytes)) == nil)
    }
}
