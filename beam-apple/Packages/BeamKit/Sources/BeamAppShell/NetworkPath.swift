import BeamCore
import Foundation
import Network

/// The device's own view of its network.
public struct NetworkPath: NetworkAvailability {
    /// Watch the default route.
    public init() {}

    public func updates() -> AsyncStream<NetworkState> {
        AsyncStream { subscriber in
            let monitor = NWPathMonitor()
            monitor.pathUpdateHandler = { path in
                subscriber.yield(
                    NetworkState(
                        id: Self.id(of: path),
                        isAvailable: path.status == .satisfied,
                        isMetered: path.isExpensive || path.isConstrained
                    )
                )
            }
            subscriber.onTermination = { _ in monitor.cancel() }
            monitor.start(queue: DispatchQueue(label: "dev.beam.network-path"))
        }
    }

    /// The interface and its gateways: one Wi-Fi network from the next, without
    /// the location permission its name would need.
    private static func id(of path: NWPath) -> String {
        let interface = path.availableInterfaces.first?.name ?? "none"
        return ([interface] + path.gateways.map { String(describing: $0) }).joined(separator: " ")
    }
}
