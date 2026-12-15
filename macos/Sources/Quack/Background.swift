import Foundation

/// Runs blocking work (disk, network, keychain) off the main thread and hands the
/// result back on it. The Rust calls behind it are safe to make from any queue.
func offMain<T: Sendable>(_ work: @escaping @Sendable () throws -> T, done: @escaping @MainActor (Result<T, Error>) -> Void) {
    DispatchQueue.global(qos: .userInitiated).async {
        let result = Result { try work() }
        DispatchQueue.main.async {
            MainActor.assumeIsolated { done(result) }
        }
    }
}
