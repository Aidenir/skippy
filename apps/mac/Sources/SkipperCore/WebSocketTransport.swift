// Linux has no Network framework. The tests of the logic there do without it.
#if canImport(Network)

import CryptoKit
import Foundation
import Network
import Security
import os

/// SHA-256 as lowercase hex, the way the server writes fingerprints.
public func fingerprint(of certificate: Data) -> String {
    SHA256.hash(data: certificate).map { String(format: "%02x", $0) }.joined()
}

/// The real connection: a WebSocket over TLS that trusts exactly one certificate.
///
/// This uses the Network framework rather than `URLSession`, because App Transport Security
/// rejects self-signed certificates on addresses outside the local network before the app
/// gets to compare the fingerprint.
public final class WebSocketTransport: Transport {
    private struct State {
        var fingerprint: String?
        var opening: CheckedContinuation<Void, any Error>?
        var waitingForPong = false
    }

    private static let connectTimeout: TimeInterval = 10
    private static let pingInterval: TimeInterval = 20
    private static let maximumMessageSize = 64 * 1024 * 1024

    private let connection: NWConnection
    private let queue = DispatchQueue(label: "skipper.connection")
    private let state = OSAllocatedUnfairLock(initialState: State())

    public init(address: String, fingerprint expected: String) throws {
        guard let url = URL(string: "wss://\(address)/"), url.host() != nil, url.port != nil
        else { throw TransportError.badAddress }

        let state = self.state
        let tls = NWProtocolTLS.Options()
        sec_protocol_options_set_min_tls_protocol_version(tls.securityProtocolOptions, .TLSv13)
        sec_protocol_options_set_verify_block(
            tls.securityProtocolOptions,
            { _, trust, complete in
                let trust = sec_trust_copy_ref(trust).takeRetainedValue()
                let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate]
                guard let certificate = chain?.first else { return complete(false) }
                let actual = fingerprint(of: SecCertificateCopyData(certificate) as Data)
                state.withLock { $0.fingerprint = actual }
                complete(actual == expected)
            }, queue)

        let webSocket = NWProtocolWebSocket.Options()
        webSocket.autoReplyPing = true
        webSocket.maximumMessageSize = Self.maximumMessageSize

        let parameters = NWParameters(tls: tls)
        parameters.defaultProtocolStack.applicationProtocols.insert(webSocket, at: 0)
        connection = NWConnection(to: .url(url), using: parameters)
        self.expected = expected
    }

    private let expected: String

    public func open() async throws -> String {
        try await withCheckedThrowingContinuation { continuation in
            state.withLock { $0.opening = continuation }
            connection.stateUpdateHandler = { [weak self] in self?.connectionChanged(to: $0) }
            connection.start(queue: queue)
            queue.asyncAfter(deadline: .now() + Self.connectTimeout) { [weak self] in
                self?.finishOpening(TransportError.unreachable("The server did not answer."))
            }
        }
        guard let fingerprint = state.withLock({ $0.fingerprint }) else {
            throw TransportError.closed
        }
        schedulePing()
        return fingerprint
    }

    private func connectionChanged(to newState: NWConnection.State) {
        switch newState {
        case .ready:
            finishOpening(nil)
        case .waiting(let error), .failed(let error):
            // `waiting` would try again by itself. The session decides that instead.
            let presented = state.withLock { $0.fingerprint }
            if let presented, presented != expected {
                finishOpening(TransportError.wrongServer)
            } else {
                finishOpening(TransportError.unreachable(error.localizedDescription))
            }
            // A connection that failed can still hold the server's last message, such as why it
            // refused, and cancelling would throw that away.
            if case .waiting = newState { connection.cancel() }
        case .cancelled:
            finishOpening(TransportError.closed)
        default:
            break
        }
    }

    private func finishOpening(_ error: (any Error)?) {
        let continuation = state.withLock { state in
            defer { state.opening = nil }
            return state.opening
        }
        guard let continuation else { return }
        if let error {
            connection.cancel()
            continuation.resume(throwing: error)
        } else {
            continuation.resume()
        }
    }

    public func send(_ message: TransportMessage) {
        switch message {
        case .text(let data): send(data, NWProtocolWebSocket.Metadata(opcode: .text))
        case .binary(let data): send(data, NWProtocolWebSocket.Metadata(opcode: .binary))
        }
    }

    private func send(_ message: Data?, _ metadata: NWProtocolWebSocket.Metadata) {
        let context = NWConnection.ContentContext(identifier: "message", metadata: [metadata])
        connection.send(
            content: message, contentContext: context, isComplete: true,
            completion: .contentProcessed { [connection] error in
                if error != nil { connection.cancel() }
            })
    }

    public func receive() async throws -> TransportMessage {
        while true {
            let (data, opcode) = try await receiveFrame()
            switch opcode {
            case .text: return .text(data)
            case .binary: return .binary(data)
            case .close: throw TransportError.closed
            default: continue
            }
        }
    }

    private func receiveFrame() async throws -> (Data, NWProtocolWebSocket.Opcode) {
        try await withCheckedThrowingContinuation { continuation in
            connection.receiveMessage { data, context, _, error in
                let metadata =
                    context?.protocolMetadata(definition: NWProtocolWebSocket.definition)
                    as? NWProtocolWebSocket.Metadata
                if error == nil, let metadata {
                    continuation.resume(returning: (data ?? Data(), metadata.opcode))
                } else {
                    continuation.resume(throwing: TransportError.closed)
                }
            }
        }
    }

    public func close() {
        connection.cancel()
    }

    /// Notices a connection that died without saying so, such as after a network change.
    private func schedulePing() {
        queue.asyncAfter(deadline: .now() + Self.pingInterval) { [weak self] in
            guard let self, self.connection.state == .ready else { return }
            let unanswered = self.state.withLock { state in
                defer { state.waitingForPong = true }
                return state.waitingForPong
            }
            if unanswered {
                self.connection.cancel()
                return
            }
            let ping = NWProtocolWebSocket.Metadata(opcode: .ping)
            ping.setPongHandler(self.queue) { [weak self] error in
                if error == nil { self?.state.withLock { $0.waitingForPong = false } }
            }
            self.send(Data("skipper".utf8), ping)
            self.schedulePing()
        }
    }
}

#endif
