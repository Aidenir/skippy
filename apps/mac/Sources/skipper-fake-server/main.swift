import Foundation
import SkipperFake

let port = CommandLine.arguments.dropFirst().first.flatMap(UInt16.init) ?? 7420
let listener = try Listener(name: "Example server", port: port)
await listener.server.addExamples()
let address = try await listener.start()

/// Unlike `print`, this also arrives at once when the output goes to a file.
func say(_ line: String) {
    FileHandle.standardOutput.write(Data((line + "\n").utf8))
}

say("The fake server is running at \(address). Stop it with Control-C.")
say("Press Return for a new pairing link. Each works once.\n")
repeat {
    say(await listener.pairingLink(at: address))
} while readLine() != nil

// Without a terminal there is no Return to wait for.
while true { try await Task.sleep(for: .seconds(3600)) }
