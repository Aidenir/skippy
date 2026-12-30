import Foundation
import SkipperFake

setvbuf(stdout, nil, _IOLBF, 0)
let port = CommandLine.arguments.dropFirst().first.flatMap(UInt16.init) ?? 7420
let listener = try Listener(name: "Example server", port: port)
await listener.server.addExamples()
let address = try await listener.start()

print("The fake server is running at \(address). Stop it with Control-C.")
print("Press Return for a new pairing link. Each works once.\n")
repeat {
    print(await listener.pairingLink(at: address))
} while readLine() != nil

// Without a terminal there is no Return to wait for.
while true { try await Task.sleep(for: .seconds(3600)) }
