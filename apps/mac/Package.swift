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
        // 2.11.2, by its commit, because a tag can be moved. The commit has the checksum of
        // the program that signs releases.
        .package(
            url: "https://github.com/sparkle-project/Sparkle",
            revision: "436ee087635f9632a2337e3f8ad0d91a6daeff65"),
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
                .product(name: "Sparkle", package: "Sparkle"),
            ],
            // Where build-app.sh puts Sparkle.
            linkerSettings: [
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])
            ]),
        // Runs against the server from crates/server when SKIPPER_SERVER says where it is.
        .testTarget(name: "RealServerTests", dependencies: ["SkipperCore", skipperProtocol]),
        .testTarget(name: "SkipperCoreTests", dependencies: ["SkipperCore", skipperProtocol]),
        .testTarget(
            name: "SkipperFakeTests",
            dependencies: ["SkipperCore", "SkipperFake", skipperProtocol]),
    ]
)
