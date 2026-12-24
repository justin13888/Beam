import BeamCoreBindings
import Foundation
import Testing

@testable import BeamFFI

/// How a core failure is phrased for a viewer.
///
/// The mapping had no tests at all, which is how it went unnoticed that the
/// core could not actually produce most of the cases it handles: every server
/// failure arrived as `.Network` until the core learned to classify from the
/// response. These cover the distinctions a screen acts on.
@Suite("Beam failure")
struct BeamFailureTests {
    /// A 403 is not a sign-in prompt: signing in again cannot grant a
    /// permission the account does not have.
    @Test("a forbidden action is marked as such rather than sent to sign-in")
    func forbiddenIsNotASignInPrompt() {
        let failure = BeamFailure.from(
            BeamError.Forbidden(detail: "admin access required", code: "about:blank")
        )

        #expect(failure.isForbidden)
        #expect(!failure.requiresSignIn)
        #expect(!failure.isRetryable)
    }

    /// Retryability is read off the error, not re-derived from the status.
    ///
    /// The core decides it in `classify` and carries it on `Server`, the way
    /// it already did on `Network`. This asserts the mapping reads it both
    /// ways round: deriving it here answered "retryable" for every status,
    /// which offered a retry for a 415 the server refuses identically forever.
    @Test("retryability is carried by the error, not re-derived")
    func retryabilityIsCarriedByTheError() {
        let transient = BeamFailure.from(
            BeamError.Server(
                status: 503, retryable: true, detail: "down", code: "about:blank"
            )
        )
        let refused = BeamFailure.from(
            BeamError.Server(
                status: 415, retryable: false, detail: "no", code: "about:blank"
            )
        )
        let malformed = BeamFailure.from(
            BeamError.BadRequest(detail: "not a valid identifier", code: "about:blank")
        )

        #expect(transient.isRetryable)
        #expect(!refused.isRetryable)
        #expect(!malformed.isRetryable)
    }

    /// A server behind mutual TLS is named as one. Retrying sends the same
    /// nothing, and signing in is what it stands in the way of.
    @Test("a client certificate this app cannot send is no reason to retry")
    func clientCertificatesAreNamed() {
        let required = BeamFailure.from(
            BeamError.ClientCertificateRequired(host: "beam.test")
        )
        let rejected = BeamFailure.from(
            BeamError.ClientCertificateRejected(host: "beam.test", reason: .refused)
        )

        for failure in [required, rejected] {
            #expect(failure.message.contains("beam.test"))
            #expect(failure.message.contains("client certificate"))
            #expect(!failure.isRetryable)
            #expect(!failure.requiresSignIn)
        }
    }
}
