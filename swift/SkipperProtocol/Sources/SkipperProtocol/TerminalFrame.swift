import Foundation

/// The bytes of a terminal, in one binary frame.
///
/// Matches `TerminalFrame` in `crates/protocol`, which describes the layout.
public enum TerminalFrame: Sendable, Equatable {
    /// From the server.
    case output(TerminalOutput)
    /// From the client. It is not sent again after a lost connection, because
    /// nobody can tell whether it arrived.
    case input(channel: UInt32, bytes: Data)

    private static let outputKind: UInt8 = 1
    private static let resetKind: UInt8 = 2
    private static let inputKind: UInt8 = 3

    public func encoded() -> Data {
        var frame = Data()
        switch self {
        case .output(let output):
            frame.append(output.reset ? Self.resetKind : Self.outputKind)
            Self.append(output.channel, to: &frame)
            Self.append(output.position, to: &frame)
            frame.append(output.bytes)
        case .input(let channel, let bytes):
            frame.append(Self.inputKind)
            Self.append(channel, to: &frame)
            frame.append(bytes)
        }
        return frame
    }

    /// Returns nil when this is not a frame of a terminal.
    public init?(_ frame: Data) {
        guard let kind = frame.first, let channel = Self.number(UInt32.self, in: frame, at: 1)
        else { return nil }
        switch kind {
        case Self.outputKind, Self.resetKind:
            guard let position = Self.number(UInt64.self, in: frame, at: 5) else { return nil }
            self = .output(
                TerminalOutput(
                    channel: channel, position: position, reset: kind == Self.resetKind,
                    bytes: Data(frame.dropFirst(13))))
        case Self.inputKind:
            self = .input(channel: channel, bytes: Data(frame.dropFirst(5)))
        default:
            return nil
        }
    }

    private static func append<T: FixedWidthInteger>(_ number: T, to frame: inout Data) {
        withUnsafeBytes(of: number.bigEndian) { frame.append(contentsOf: $0) }
    }

    /// The highest byte comes first.
    private static func number<T: FixedWidthInteger>(
        _ type: T.Type, in frame: Data, at offset: Int
    ) -> T? {
        let bytes = frame.dropFirst(offset).prefix(T.bitWidth / 8)
        guard bytes.count == T.bitWidth / 8 else { return nil }
        return bytes.reduce(0) { $0 << 8 | T($1) }
    }
}

public struct TerminalOutput: Sendable, Equatable {
    public let channel: UInt32
    /// How much output the terminal had before these bytes. The client adds their
    /// number to it, and gives the sum as `after` when it attaches again.
    public let position: UInt64
    /// The client empties its screen first. The bytes then draw it again.
    public let reset: Bool
    public let bytes: Data

    public init(channel: UInt32, position: UInt64, reset: Bool, bytes: Data) {
        self.channel = channel
        self.position = position
        self.reset = reset
        self.bytes = bytes
    }
}
