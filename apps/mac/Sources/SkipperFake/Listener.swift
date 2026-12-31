#if canImport(Network)

import Foundation
import Network
import Security
import SkipperCore
import SkipperProtocol

/// Serves a `FakeServer` over the real connection: a WebSocket over TLS on this Mac only.
public final class Listener: Sendable {
    public let server: FakeServer
    private let listener: NWListener
    private let queue = DispatchQueue(label: "skipper.fake-server")

    /// Port 0 picks a free one.
    public init(name: String, port: UInt16 = 0, pace: Duration = .milliseconds(60)) throws {
        let (identity, certificate) = try makeIdentity()
        server = FakeServer(name: name, fingerprint: fingerprint(of: certificate), pace: pace)

        let tls = NWProtocolTLS.Options()
        guard let localIdentity = sec_identity_create(identity) else { throw FakeServerError.identity }
        sec_protocol_options_set_local_identity(tls.securityProtocolOptions, localIdentity)

        let webSocket = NWProtocolWebSocket.Options()
        webSocket.autoReplyPing = true
        // Only web browsers send an Origin header, and they are not let in.
        webSocket.setClientRequestHandler(queue) { _, headers in
            let fromBrowser = headers.contains { $0.name.lowercased() == "origin" }
            return NWProtocolWebSocket.Response(
                status: fromBrowser ? .reject : .accept, subprotocol: nil)
        }

        let parameters = NWParameters(tls: tls)
        parameters.requiredLocalEndpoint = .hostPort(
            host: .ipv4(.loopback), port: NWEndpoint.Port(rawValue: port) ?? .any)
        parameters.defaultProtocolStack.applicationProtocols.insert(webSocket, at: 0)
        listener = try NWListener(using: parameters)
    }

    /// Starts listening and returns the address.
    public func start() async throws -> String {
        listener.newConnectionHandler = { [server, queue] in
            serve($0, with: server, on: queue)
        }
        return try await withCheckedThrowingContinuation { continuation in
            listener.stateUpdateHandler = { [listener] state in
                switch state {
                case .ready:
                    listener.stateUpdateHandler = nil
                    let port = listener.port?.rawValue ?? 0
                    continuation.resume(returning: "127.0.0.1:\(port)")
                case .failed(let error):
                    listener.stateUpdateHandler = nil
                    continuation.resume(throwing: error)
                default: break
                }
            }
            listener.start(queue: queue)
        }
    }

    public func stop() {
        listener.cancel()
    }

    public func pairingLink(at address: String) async -> String {
        let code = await server.makePairingCode()
        return "skipper://pair?address=\(address)&fingerprint=\(server.fingerprint)&code=\(code)"
    }
}

private func serve(_ connection: NWConnection, with server: FakeServer, on queue: DispatchQueue) {
    let (messages, received) = AsyncStream.makeStream(of: TransportMessage.self)
    connection.stateUpdateHandler = { state in
        switch state {
        case .failed, .cancelled: received.finish()
        default: break
        }
    }
    receive(on: connection, into: received)
    connection.start(queue: queue)
    Task {
        let id = await server.connect { message in
            let data = message.flatMap { try? JSONEncoder().encode($0) }
            let opcode: NWProtocolWebSocket.Opcode = data == nil ? .close : .text
            let context = NWConnection.ContentContext(
                identifier: "message", metadata: [NWProtocolWebSocket.Metadata(opcode: opcode)])
            connection.send(
                content: data, contentContext: context, isComplete: true,
                completion: .contentProcessed { error in
                    // After a close, the other side leaves once it has read everything.
                    if error != nil { connection.cancel() }
                })
        } frames: { frame in
            let context = NWConnection.ContentContext(
                identifier: "frame", metadata: [NWProtocolWebSocket.Metadata(opcode: .binary)])
            connection.send(
                content: frame.encoded(), contentContext: context, isComplete: true,
                completion: .contentProcessed { error in
                    if error != nil { connection.cancel() }
                })
        }
        for await message in messages {
            guard await server.receive(message, from: id) else { break }
        }
        await server.disconnect(id)
        connection.cancel()
    }
}

private func receive(
    on connection: NWConnection, into received: AsyncStream<TransportMessage>.Continuation
) {
    connection.receiveMessage { data, context, _, error in
        let metadata =
            context?.protocolMetadata(definition: NWProtocolWebSocket.definition)
            as? NWProtocolWebSocket.Metadata
        guard error == nil, let data, let metadata else { return received.finish() }
        switch metadata.opcode {
        case .text: received.yield(.text(data))
        case .binary: received.yield(.binary(data))
        default: return received.finish()
        }
        receive(on: connection, into: received)
    }
}

public enum FakeServerError: Error {
    case identity
}

/// Makes a certificate that only lives as long as this process.
///
/// macOS has no call for making a certificate, so this asks its own openssl.
private func makeIdentity() throws -> (SecIdentity, Data) {
    let files = FileManager.default
    let folder = files.temporaryDirectory.appending(path: "skipper-\(UUID().uuidString)")
    try files.createDirectory(
        at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    defer { try? files.removeItem(at: folder) }

    func openssl(_ arguments: String...) throws {
        let process = Process()
        process.executableURL = URL(filePath: "/usr/bin/openssl")
        process.arguments = arguments
        process.currentDirectoryURL = folder
        process.standardError = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw FakeServerError.identity }
    }
    let password = UUID().uuidString
    try openssl(
        "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30",
        "-subj", "/CN=Skipper fake server", "-keyout", "key.pem", "-out", "cert.pem")
    try openssl(
        "pkcs12", "-export", "-inkey", "key.pem", "-in", "cert.pem", "-out", "identity.p12",
        "-passout", "pass:\(password)")

    let options: [CFString: Any] = [
        kSecImportExportPassphrase: password, kSecImportToMemoryOnly: true,
    ]
    var imported: CFArray?
    let data = try Data(contentsOf: folder.appending(path: "identity.p12"))
    guard SecPKCS12Import(data as CFData, options as CFDictionary, &imported) == errSecSuccess,
        let entry = (imported as? [[CFString: Any]])?.first,
        let value = entry[kSecImportItemIdentity]
    else { throw FakeServerError.identity }
    let identity = value as! SecIdentity
    var certificate: SecCertificate?
    guard SecIdentityCopyCertificate(identity, &certificate) == errSecSuccess, let certificate
    else { throw FakeServerError.identity }
    return (identity, SecCertificateCopyData(certificate) as Data)
}

#endif
