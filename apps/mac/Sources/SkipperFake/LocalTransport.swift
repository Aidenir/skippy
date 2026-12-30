import Foundation
import SkipperCore
import SkipperProtocol

/// Connects to a `FakeServer` in the same process, without a network.
public final class LocalTransport: Transport {
    private let server: FakeServer
    private let expected: String
    private let outgoing: AsyncStream<Data>.Continuation
    private let outgoingMessages: AsyncStream<Data>
    private let incoming: AsyncStream<Data>.Continuation
    private let reader: Reader

    /// An iterator can only be used from one place at a time, which the actor sees to.
    private actor Reader {
        private var iterator: AsyncStream<Data>.Iterator

        init(_ stream: AsyncStream<Data>) {
            iterator = stream.makeAsyncIterator()
        }

        func next() async -> Data? {
            var copy = iterator
            defer { iterator = copy }
            return await copy.next(isolation: self)
        }
    }

    public init(server: FakeServer, fingerprint: String) {
        self.server = server
        expected = fingerprint
        (outgoingMessages, outgoing) = AsyncStream.makeStream()
        let (messages, incoming) = AsyncStream.makeStream(of: Data.self)
        self.incoming = incoming
        reader = Reader(messages)
    }

    public func open() async throws -> String {
        guard server.fingerprint == expected else { throw TransportError.wrongServer }
        let incoming = incoming
        let id = await server.connect { message in
            if let message, let data = try? JSONEncoder().encode(message) {
                incoming.yield(data)
            } else {
                incoming.finish()
            }
        }
        Task { [server, outgoingMessages] in
            for await data in outgoingMessages {
                guard let message = try? JSONDecoder().decode(ClientMessage.self, from: data)
                else { break }
                await server.receive(message, from: id)
            }
            await server.disconnect(id)
        }
        return server.fingerprint
    }

    public func send(_ message: Data) {
        outgoing.yield(message)
    }

    public func receive() async throws -> Data {
        guard let data = await reader.next() else { throw TransportError.closed }
        return data
    }

    public func close() {
        outgoing.finish()
        incoming.finish()
    }
}
