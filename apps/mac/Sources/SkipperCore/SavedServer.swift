import Foundation
import SkipperProtocol

/// A server this Mac is paired with.
public struct SavedServer: Codable, Sendable, Equatable, Identifiable {
    public let id: UUID
    public var name: String
    public let address: String
    public let fingerprint: String
    public let deviceId: DeviceId
    public let key: DeviceKey

    public init(
        id: UUID = UUID(), name: String, address: String, fingerprint: String,
        deviceId: DeviceId, key: DeviceKey
    ) {
        self.id = id
        self.name = name
        self.address = address
        self.fingerprint = fingerprint
        self.deviceId = deviceId
        self.key = key
    }

    /// The server runs on the same machine as this app.
    public var isLocal: Bool {
        ["127.0.0.1:", "[::1]:", "localhost:"].contains { address.hasPrefix($0) }
    }
}

/// Keeps the paired servers in a file that only this user can read.
public struct ServerFile: Sendable {
    private let url: URL

    public init(url: URL) {
        self.url = url
    }

    public static var standard: ServerFile {
        // This way of asking for the folder also exists on Linux.
        let folder = FileManager.default.urls(
            for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return ServerFile(url: folder.appending(path: "Skipper/servers.json"))
    }

    public func load() throws -> [SavedServer] {
        guard FileManager.default.fileExists(atPath: url.path) else { return [] }
        return try JSONDecoder().decode([SavedServer].self, from: Data(contentsOf: url))
    }

    public func save(_ servers: [SavedServer]) throws {
        let files = FileManager.default
        let folder = url.deletingLastPathComponent()
        try files.createDirectory(
            at: folder, withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])

        // The new file is private before it gets its content, and then takes the old one's place.
        let temporary = folder.appending(path: ".servers-\(UUID().uuidString)")
        let created = files.createFile(
            atPath: temporary.path, contents: nil, attributes: [.posixPermissions: 0o600])
        guard created else { throw CocoaError(.fileWriteUnknown) }
        do {
            try JSONEncoder().encode(servers).write(to: temporary)
            guard rename(temporary.path, url.path) == 0 else {
                throw CocoaError(.fileWriteUnknown)
            }
        } catch {
            try? files.removeItem(at: temporary)
            throw error
        }
    }
}
