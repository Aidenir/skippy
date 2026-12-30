// swift-tools-version: 6.0
import PackageDescription

let skipperProtocol: Target.Dependency = .product(
    name: "SkipperProtocol", package: "SkipperProtocol")

let package = Package(
    name: "SkipperMac",
    platforms: [.macOS(.v15)],
    products: [
        .executable(name: "Skipper", targets: ["Skipper"]),
    ],
    dependencies: [
        .package(path: "../../swift/SkipperProtocol"),
        // Draws the terminals.
        .package(url: "https://github.com/migueldeicaza/SwiftTerm", exact: "1.21.0"),
    ],
    targets: [
        // Connection, pairing and state. No user interface.
        .target(name: "SkipperCore", dependencies: [skipperProtocol]),
        // A server that speaks the real protocol with an agent that only pretends.
        .target(name: "SkipperFake", dependencies: ["SkipperCore", skipperProtocol]),
        .executableTarget(
            name: "Skipper",
            dependencies: [
                "SkipperCore", "SkipperFake", skipperProtocol,
                .product(name: "SwiftTerm", package: "SwiftTerm"),
            ]),
        // Runs against the server from crates/server when SKIPPER_SERVER says where it is.
        .testTarget(
            name: "RealServerTests",
            dependencies: [
                "SkipperCore", skipperProtocol,
                .product(name: "SwiftTerm", package: "SwiftTerm"),
            ]),
        .testTarget(name: "SkipperCoreTests", dependencies: ["SkipperCore", skipperProtocol]),
        .testTarget(
            name: "SkipperFakeTests",
            dependencies: ["SkipperCore", "SkipperFake", skipperProtocol]),
    ]
)
