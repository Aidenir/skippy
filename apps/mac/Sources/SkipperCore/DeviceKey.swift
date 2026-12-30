import CryptoKit
import Foundation

/// The private key this Mac uses with one server.
///
/// In the Secure Enclave case the data is only a handle that works on this Mac.
public enum DeviceKey: Codable, Sendable, Equatable {
    case secureEnclave(Data)
    case software(Data)

    public static func make() -> DeviceKey {
        if SecureEnclave.isAvailable, let key = try? SecureEnclave.P256.Signing.PrivateKey() {
            return .secureEnclave(key.dataRepresentation)
        }
        return makeSoftware()
    }

    public static func makeSoftware() -> DeviceKey {
        .software(P256.Signing.PrivateKey().rawRepresentation)
    }

    /// Uncompressed, in standard base64.
    public func publicKey() throws -> String {
        let key =
            switch self {
            case .secureEnclave(let data):
                try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: data).publicKey
            case .software(let data):
                try P256.Signing.PrivateKey(rawRepresentation: data).publicKey
            }
        return key.x963Representation.base64EncodedString()
    }

    /// ECDSA with SHA-256, DER encoded, in standard base64.
    public func sign(_ text: String) throws -> String {
        let message = Data(text.utf8)
        let signature =
            switch self {
            case .secureEnclave(let data):
                try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: data)
                    .signature(for: message)
            case .software(let data):
                try P256.Signing.PrivateKey(rawRepresentation: data).signature(for: message)
            }
        return signature.derRepresentation.base64EncodedString()
    }
}
