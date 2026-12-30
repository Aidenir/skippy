import Foundation

/// The newest protocol version these types describe.
public let protocolVersion: UInt32 = 2

/// What the server shows when a device should be paired.
///
/// Matches `PairingLink` in `crates/protocol`.
public struct PairingLink: Sendable, Equatable {
    /// Host and port, such as `127.0.0.1:7420` or `[::1]:7420`.
    public let address: String
    /// SHA-256 of the server's certificate in DER form, as lowercase hex.
    public let fingerprint: String
    /// Works once, for five minutes.
    public let code: String

    /// Returns nil when the text is not a valid pairing link.
    public init?(_ text: String) {
        let prefix = "skipper://pair?"
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix(prefix) else { return nil }

        var values: [String: String] = [:]
        for pair in trimmed.dropFirst(prefix.count).split(separator: "&") {
            let parts = pair.split(separator: "=", maxSplits: 1)
            guard parts.count == 2 else { return nil }
            guard values.updateValue(String(parts[1]), forKey: String(parts[0])) == nil else {
                return nil
            }
        }

        guard let address = values["address"],
            let fingerprint = values["fingerprint"],
            let code = values["code"],
            fingerprint.utf8.count == 64,
            fingerprint.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) })
        else { return nil }

        self.address = address
        self.fingerprint = fingerprint
        self.code = code
    }
}

/// The text a device signs to sign in, with ECDSA on P-256 and SHA-256.
///
/// `fingerprint` has to be the one of the certificate the server presented on
/// this connection, after checking it against the one from pairing.
public func signInText(
    challenge: String, fingerprint: String, deviceId: DeviceId, protocolVersion: UInt32
) -> String {
    "skipper-sign-in\n\(challenge)\n\(fingerprint)\n\(deviceId)\n\(protocolVersion)"
}
