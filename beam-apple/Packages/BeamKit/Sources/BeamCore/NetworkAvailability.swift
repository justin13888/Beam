/// The network the device is on, as far as playback cares.
public struct NetworkState: Equatable, Sendable {
    /// Tells this network from another one, and nothing else about it.
    public var id: String
    /// Whether there is a network at all.
    public var isAvailable: Bool
    /// Whether somebody pays for it by the byte, or asked for little of it to
    /// be used.
    public var isMetered: Bool

    /// Memberwise.
    public init(id: String, isAvailable: Bool = true, isMetered: Bool = false) {
        self.id = id
        self.isAvailable = isAvailable
        self.isMetered = isMetered
    }
}

/// What the device says of its own network.
public protocol NetworkAvailability: Sendable {
    /// The network now, then each time it changes.
    func updates() -> AsyncStream<NetworkState>
}

extension NetworkAvailability {
    /// The network now.
    public func current() async -> NetworkState? {
        for await state in updates() { return state }
        return nil
    }
}
