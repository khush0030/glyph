// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "audiocap",
    platforms: [.macOS(.v14)],
    targets: [
        // Pure decision logic for Zoom / Teams speaker names (no AX calls), so
        // it can be unit-tested with `swift test` on fixture trees.
        .target(
            name: "SpeakerLogic",
            path: "Sources/SpeakerLogic"
        ),
        .executableTarget(
            name: "audiocap",
            dependencies: ["SpeakerLogic"],
            path: "Sources/audiocap"
        ),
        .testTarget(
            name: "SpeakerLogicTests",
            dependencies: ["SpeakerLogic"],
            path: "Tests/SpeakerLogicTests"
        ),
    ]
)
