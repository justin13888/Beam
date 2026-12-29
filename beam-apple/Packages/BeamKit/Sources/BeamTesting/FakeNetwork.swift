import BeamCore
import os

/// A network the test connects, disconnects and swaps for another.
public final class FakeNetwork: NetworkAvailability, Sendable {
    private struct State {
        var network: NetworkState
        var followers: [AsyncStream<NetworkState>.Continuation] = []
    }

    private let state: OSAllocatedUnfairLock<State>

    /// Start on `network`.
    public init(_ network: NetworkState = NetworkState(id: "home")) {
        state = OSAllocatedUnfairLock(initialState: State(network: network))
    }

    /// Change something about the network.
    public func change(_ mutate: @Sendable (inout NetworkState) -> Void) {
        state.withLock { state in
            mutate(&state.network)
            for follower in state.followers { follower.yield(state.network) }
        }
    }

    public func updates() -> AsyncStream<NetworkState> {
        AsyncStream { follower in
            state.withLock { state in
                follower.yield(state.network)
                state.followers.append(follower)
            }
        }
    }
}
