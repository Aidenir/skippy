import Foundation
import SkipperProtocol

public enum ConnectError: Error, Equatable {
    case refused(RefusedReason)
    /// The server speaks no version that this app speaks.
    case serverTooOld
    case serverTooNew
    case unexpectedMessage
}

extension Transport {
    func send(_ message: ClientMessage) {
        // These types hold nothing that JSON cannot express.
        guard let data = try? JSONEncoder().encode(message) else { return }
        send(.text(data))
    }

    func receiveMessage() async throws -> ServerMessage {
        guard case .text(let data) = try await receive() else {
            throw ConnectError.unexpectedMessage
        }
        return try JSONDecoder().decode(ServerMessage.self, from: data)
    }

    func receiveHello() async throws -> Hello {
        guard case .hello(let hello) = try await receiveMessage() else {
            throw ConnectError.unexpectedMessage
        }
        if hello.newestProtocol < protocolVersion { throw ConnectError.serverTooOld }
        if hello.oldestProtocol > protocolVersion { throw ConnectError.serverTooNew }
        return hello
    }

    func signIn(
        _ hello: Hello, fingerprint: String, deviceId: DeviceId, key: DeviceKey
    ) async throws -> Welcome {
        let text = signInText(
            challenge: hello.challenge, fingerprint: fingerprint, deviceId: deviceId,
            protocolVersion: protocolVersion)
        send(
            .signIn(
                SignIn(
                    deviceId: deviceId, protocol: protocolVersion, signature: try key.sign(text))))
        switch try await receiveMessage() {
        case .welcome(let welcome): return welcome
        case .refused(let refused): throw ConnectError.refused(refused.reason)
        default: throw ConnectError.unexpectedMessage
        }
    }
}

/// Registers this Mac with the server in a pairing link.
///
/// The connection only opens if the certificate matches the link, so the code never reaches
/// another server.
public func pair(
    with link: PairingLink, deviceName: String, key: DeviceKey = .make(),
    connect: TransportFactory
) async throws -> SavedServer {
    let transport = try connect(link.address, link.fingerprint)
    defer { transport.close() }
    return try await withTaskCancellationHandler {
        let fingerprint = try await transport.open()
        let hello = try await transport.receiveHello()
        transport.send(
            .pair(Pair(code: link.code, deviceName: deviceName, publicKey: try key.publicKey())))
        let deviceId: DeviceId
        switch try await transport.receiveMessage() {
        case .paired(let paired): deviceId = paired.deviceId
        case .refused(let refused): throw ConnectError.refused(refused.reason)
        default: throw ConnectError.unexpectedMessage
        }
        let welcome = try await transport.signIn(
            hello, fingerprint: fingerprint, deviceId: deviceId, key: key)
        return SavedServer(
            name: welcome.serverName, address: link.address, fingerprint: link.fingerprint,
            deviceId: deviceId, key: key)
    } onCancel: {
        transport.close()
    }
}

/// What went wrong, in words for the user.
public func describe(_ error: any Error) -> String {
    switch error {
    case TransportError.badAddress:
        "The server's address is not valid."
    case TransportError.wrongServer:
        "Another server answered at this address. Its certificate is not the one from pairing."
    case TransportError.unreachable(let reason):
        "The server could not be reached. \(reason)"
    case TransportError.closed:
        "The connection was closed."
    case ConnectError.refused(.pairingFailed):
        "The pairing link is wrong, already used or more than five minutes old. Make a new one on the server."
    case ConnectError.refused(.signInFailed):
        "The server does not know this Mac any more. Pair it again."
    case ConnectError.refused(.deviceRemoved):
        "This Mac was removed from the server. Pair it again to get back in."
    case ConnectError.serverTooOld:
        "The server is older than this app. Update the server."
    case ConnectError.serverTooNew, ConnectError.refused(.unsupportedProtocol):
        "The server is newer than this app. Update the app."
    case ConnectError.refused(.badMessage), ConnectError.unexpectedMessage, is DecodingError:
        "The app and the server did not understand each other. Check that both are up to date."
    default:
        error.localizedDescription
    }
}
