// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "SkipperProtocol",
    products: [
        .library(name: "SkipperProtocol", targets: ["SkipperProtocol"])
    ],
    targets: [
        .target(name: "SkipperProtocol"),
        .testTarget(name: "SkipperProtocolTests", dependencies: ["SkipperProtocol"]),
    ]
)
