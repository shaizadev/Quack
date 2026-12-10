// swift-tools-version:5.9
// Quack for macOS: a SwiftUI overlay in a non-activating NSPanel over quack-core.
// Build with ./build.sh, which makes the Rust static library and Swift bindings first.
import PackageDescription

let package = Package(
    name: "Quack",
    platforms: [.macOS(.v14)],
    targets: [
        // C header and module map for the UniFFI scaffolding (header copied in by build.sh).
        .systemLibrary(name: "quack_ffiFFI", path: "Sources/quack_ffiFFI"),
        .executableTarget(
            name: "Quack",
            dependencies: ["quack_ffiFFI"],
            path: "Sources/Quack",
            linkerSettings: [.unsafeFlags(["-L\(Context.packageDirectory)/build/ffi"])]
        ),
    ]
)
