import Foundation
import Network

/// The device's own view of whether it has a network.
public struct NetworkPath: NetworkAvailability {
    /// Watch the default route.
    public init() {}

    public func updates() -> AsyncStream<Bool> {
        AsyncStream { subscriber in
            let monitor = NWPathMonitor()
            monitor.pathUpdateHandler = { path in
                subscriber.yield(path.status == .satisfied)
            }
            subscriber.onTermination = { _ in monitor.cancel() }
            monitor.start(queue: DispatchQueue(label: "dev.beam.network-path"))
        }
    }
}
