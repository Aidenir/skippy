// swift-tools-version: 6.0
import PackageDescription

let skipperProtocol: Target.Dependency = .product(
    name: "SkipperProtocol", package: "SkipperProtocol")

var dependencies: [Package.Dependency] = [.package(path: "../../swift/SkipperProtocol")]
var targets: [Target] = []
var products: [Product] = []

#if os(Linux)
    // Only the logic builds here, so that its tests need no Mac. This has the parts of CryptoKit
    // that it uses.
    dependencies.append(.package(url: "https://github.com/apple/swift-crypto", exact: "3.15.1"))
    let system: [Target.Dependency] = [.product(name: "Crypto", package: "swift-crypto")]
#else
    let system: [Target.Dependency] = []
    // Draws the terminals. This is 1.21.0, by its commit for the same reason as Sparkle.
    let swiftTerm: Target.Dependency = .product(name: "SwiftTerm", package: "SwiftTerm")
    dependencies.append(
        .package(
            url: "https://github.com/migueldeicaza/SwiftTerm",
            revision: "222bb3b8dfeeb64ebc37873f5564e5fd241fcbb5"))
    let sparkle: Target.Dependency = .product(name: "Sparkle", package: "Sparkle")
    // 2.11.2, by its commit, because a tag can be moved. The commit has the checksum of
    // the program that signs releases.
    dependencies.append(
        .package(
            url: "https://github.com/sparkle-project/Sparkle",
            revision: "436ee087635f9632a2337e3f8ad0d91a6daeff65"))
    products.append(.executable(name: "Skipper", targets: ["Skipper"]))
    targets += [
        .executableTarget(
            name: "Skipper",
            dependencies: ["SkipperCore", "SkipperFake", skipperProtocol, swiftTerm, sparkle],
            // Where build-app.sh puts Sparkle.
            linkerSettings: [
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])
            ]),
        .testTarget(name: "SkipperTests", dependencies: ["Skipper", "SkipperCore"]),
        // Runs against the server from crates/server when SKIPPER_SERVER says where it is.
        .testTarget(
            name: "RealServerTests", dependencies: ["SkipperCore", skipperProtocol, swiftTerm]),
    ]
#endif

targets += [
    // Connection, pairing and state. No user interface.
    .target(name: "SkipperCore", dependencies: [skipperProtocol] + system),
    // A server that speaks the real protocol with an agent that only pretends.
    .target(name: "SkipperFake", dependencies: ["SkipperCore", skipperProtocol] + system),
    .testTarget(
        name: "SkipperCoreTests", dependencies: ["SkipperCore", skipperProtocol] + system),
    .testTarget(
        name: "SkipperFakeTests", dependencies: ["SkipperCore", "SkipperFake", skipperProtocol]),
]

let package = Package(
    name: "SkipperMac",
    platforms: [.macOS(.v15)],
    products: products,
    dependencies: dependencies,
    targets: targets
)
