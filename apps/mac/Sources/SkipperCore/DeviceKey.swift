#if canImport(CryptoKit)
    import CryptoKit
#else
    import Crypto
#endif
import Foundation

/// The private key this Mac uses with one server.
///
/// In the Secure Enclave case the data is only a handle that works on this Mac.
public enum DeviceKey: Codable, Sendable, Equatable {
    case secureEnclave(Data)
    case software(Data)

    public static func make() -> DeviceKey {
        #if canImport(CryptoKit)
            if SecureEnclave.isAvailable, let key = try? SecureEnclave.P256.Signing.PrivateKey() {
                return .secureEnclave(key.dataRepresentation)
            }
        #endif
        return makeSoftware()
    }

    public static func makeSoftware() -> DeviceKey {
        .software(P256.Signing.PrivateKey().rawRepresentation)
    }

    /// Uncompressed, in standard base64.
    public func publicKey() throws -> String {
        let key =
            switch self {
            case .secureEnclave(let data): try Self.enclaveKey(data).publicKey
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
            case .secureEnclave(let data): try Self.enclaveKey(data).signature(for: message)
            case .software(let data):
                try P256.Signing.PrivateKey(rawRepresentation: data).signature(for: message)
            }
        return signature.derRepresentation.base64EncodedString()
    }

    #if canImport(CryptoKit)
        private static func enclaveKey(
            _ data: Data
        ) throws -> SecureEnclave.P256.Signing.PrivateKey {
            try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: data)
        }
    #else
        /// Only the tests run without a Secure Enclave, and they never make such a key.
        private static func enclaveKey(_ data: Data) throws -> P256.Signing.PrivateKey {
            throw CocoaError(.featureUnsupported)
        }
    #endif
}
