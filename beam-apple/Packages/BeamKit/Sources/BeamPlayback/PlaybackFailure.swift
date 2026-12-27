import BeamFFI
import Foundation

/// Why playback stopped, or never started.
public struct PlaybackFailure: Error, Equatable, Sendable {
    /// A message fit to show.
    public let message: String
    /// Whether the connection to the server was lost, rather than the file or
    /// this device being the problem.
    public let isConnectionLoss: Bool

    /// Memberwise.
    public init(message: String, isConnectionLoss: Bool = false) {
        self.message = message
        self.isConnectionLoss = isConnectionLoss
    }

    /// Describe any error an engine or the core raised.
    public static func from(_ error: any Error) -> PlaybackFailure {
        if let failure = error as? PlaybackFailure { return failure }
        return PlaybackFailure(
            message: BeamFailure.from(error).message,
            isConnectionLoss: isConnectionLoss(error)
        )
    }

    /// Whether `error`, or anything it wraps, is a connection that failed.
    ///
    /// AVFoundation reports a dropped connection as an error of its own with
    /// the `URLError` underneath.
    static func isConnectionLoss(_ error: any Error) -> Bool {
        var next: NSError? = error as NSError
        while let error = next {
            if error.domain == NSURLErrorDomain, connectionLosses.contains(error.code) {
                return true
            }
            next = error.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return false
    }

    private static let connectionLosses: Set<Int> = [
        NSURLErrorCannotConnectToHost, NSURLErrorCannotFindHost, NSURLErrorDataNotAllowed,
        NSURLErrorDNSLookupFailed, NSURLErrorNetworkConnectionLost,
        NSURLErrorNotConnectedToInternet, NSURLErrorTimedOut,
    ]
}
