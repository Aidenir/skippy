import Foundation

/// A whole message, the way a WebSocket carries it.
public enum TransportMessage: Sendable, Equatable {
    /// JSON.
    case text(Data)
    /// The bytes of a terminal.
    case binary(Data)
}

/// One connection to a server that carries whole messages.
public protocol Transport: Sendable {
    /// Connects, and returns the fingerprint of the certificate the server presented.
    func open() async throws -> String
    /// Queues a message. If it cannot be sent, the connection closes and `receive` throws.
    func send(_ message: TransportMessage)
    /// Waits for the next message.
    func receive() async throws -> TransportMessage
    func close()
}

public enum TransportError: Error, Equatable {
    case badAddress
    /// The certificate is not the one from pairing.
    case wrongServer
    case unreachable(String)
    case closed
}

/// Makes a connection to an address that has to present the certificate with this fingerprint.
public typealias TransportFactory =
    @Sendable (_ address: String, _ fingerprint: String) throws -> any Transport
