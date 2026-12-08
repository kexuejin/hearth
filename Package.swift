// swift-tools-version: 5.9
// Swift Package Manager manifest for Hearth (consumes HearthFFI.xcframework built by scripts/build-xcframework.sh).
import PackageDescription

let package = Package(
    name: "Hearth",
    platforms: [
        .iOS(.v15),
        .macOS(.v13),
    ],
    products: [
        .library(
            name: "Hearth",
            targets: ["Hearth"]
        ),
    ],
    targets: [
        .binaryTarget(
            name: "HearthFFI",
            path: "HearthFFI.xcframework"
        ),
        .target(
            name: "Hearth",
            dependencies: ["HearthFFI"],
            path: "Sources/Hearth"
        ),
    ]
)
