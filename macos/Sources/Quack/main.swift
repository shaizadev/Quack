import AppKit

// `Quack --self-test` checks the window geometry and exits (no window).
if CommandLine.arguments.contains("--self-test") {
    let failed = Geometry.selfTest()
    print(failed.isEmpty ? "self-test ok" : "self-test FAILED: \(failed.joined(separator: ", "))")
    exit(failed.isEmpty ? 0 : 1)
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()  // app.delegate is weak; this local lives as long as run()
    app.delegate = delegate
    app.run()
}
