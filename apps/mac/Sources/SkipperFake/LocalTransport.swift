import Foundation
import SkipperCore
import SkipperProtocol

/// Connects to a `FakeServer` in the same process, without a network.
public final class LocalTransport: Transport {
    private let server: FakeServer
    private let expected: String
    private let outgoing: AsyncStream<TransportMessage>.Continuation
    private let outgoingMessages: AsyncStream<TransportMessage>
    private let incoming: AsyncStream<TransportMessage>.Continuation
    private let reader: Reader

    /// An iterator can only be used from one place at a time, which the actor sees to.
    private actor Reader {
        private var iterator: AsyncStream<TransportMessage>.Iterator

        init(_ stream: AsyncStream<TransportMessage>) {
            iterator = stream.makeAsyncIterator()
        }

        func next() async -> TransportMessage? {
            var copy = iterator
            defer { iterator = copy }
            return await copy.next(isolation: self)
        }
    }

    public init(server: FakeServer, fingerprint: String) {
        self.server = server
        expected = fingerprint
        (outgoingMessages, outgoing) = AsyncStream.makeStream()
        let (messages, incoming) = AsyncStream.makeStream(of: TransportMessage.self)
        self.incoming = incoming
        reader = Reader(messages)
    }

    public func open() async throws -> String {
        guard server.fingerprint == expected else { throw TransportError.wrongServer }
        let incoming = incoming
        let id = await server.connect { message in
            if let message, let data = try? JSONEncoder().encode(message) {
                incoming.yield(.text(data))
            } else {
                incoming.finish()
            }
        } frames: {
            incoming.yield(.binary($0.encoded()))
        }
        Task { [server, outgoingMessages] in
            for await message in outgoingMessages {
                guard await server.receive(message, from: id) else { break }
            }
            await server.disconnect(id)
        }
        return server.fingerprint
    }

    public func send(_ message: TransportMessage) {
        outgoing.yield(message)
    }

    public func receive() async throws -> TransportMessage {
        guard let message = await reader.next() else { throw TransportError.closed }
        return message
    }

    public func close() {
        outgoing.finish()
        incoming.finish()
    }
}
