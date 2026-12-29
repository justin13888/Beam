import BeamFFI
import Foundation

/// Why playback stopped, or never started.
public struct PlaybackFailure: Error, Equatable, Sendable {
    /// A message fit to show.
    public let message: String
    /// What the read that failed came to; `nil` where the file or this device
    /// was the problem, which reading again does not change.
    public let readFailure: ReadFailure?

    /// Whether the connection to the server was lost, rather than the file or
    /// this device being the problem.
    public var isConnectionLoss: Bool { readFailure == .noAnswer }

    /// Memberwise.
    public init(message: String, readFailure: ReadFailure? = nil) {
        self.message = message
        self.readFailure = readFailure
    }

    /// The same, for what can only tell a lost connection from the rest.
    public init(message: String, isConnectionLoss: Bool) {
        self.init(message: message, readFailure: isConnectionLoss ? .noAnswer : nil)
    }

    /// The core's verdict that there is no use in trying again.
    public init(stoppedBy cause: StopCause) {
        switch cause {
        case .unreachable:
            self.init(
                message: """
                    The server could not be reached. Check that it is running and that this \
                    device is connected.
                    """,
                readFailure: .noAnswer
            )
        case .serverError:
            self.init(
                message: "The server is having problems and could not send the film.",
                readFailure: .serverError
            )
        case .refused:
            self.init(
                message: "The server refused to play this. You may have to sign in again.",
                readFailure: .refused
            )
        case .missing:
            self.init(message: "This file is no longer on the server.", readFailure: .missing)
        }
    }

    /// Describe any error an engine or the core raised.
    public static func from(_ error: any Error) -> PlaybackFailure {
        if let failure = error as? PlaybackFailure { return failure }
        return PlaybackFailure(
            message: BeamFailure.from(error).message,
            readFailure: readFailure(in: error)
        )
    }

    /// What `error`, or anything it wraps, says of a read; `nil` where it was
    /// not one that failed.
    ///
    /// AVFoundation reports a dropped connection as an error of its own with
    /// the `URLError` underneath.
    static func readFailure(in error: any Error) -> ReadFailure? {
        var next: NSError? = error as NSError
        while let error = next {
            if error.domain == NSURLErrorDomain, let failure = readFailure(ofCode: error.code) {
                return failure
            }
            next = error.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return nil
    }

    private static func readFailure(ofCode code: Int) -> ReadFailure? {
        switch code {
        case NSURLErrorCannotConnectToHost, NSURLErrorCannotFindHost, NSURLErrorDataNotAllowed,
            NSURLErrorDNSLookupFailed, NSURLErrorNetworkConnectionLost,
            NSURLErrorNotConnectedToInternet, NSURLErrorTimedOut:
            .noAnswer
        case NSURLErrorBadServerResponse:
            .serverError
        case NSURLErrorUserAuthenticationRequired, NSURLErrorNoPermissionsToReadFile:
            .refused
        case NSURLErrorFileDoesNotExist, NSURLErrorResourceUnavailable:
            .missing
        default:
            nil
        }
    }
}
