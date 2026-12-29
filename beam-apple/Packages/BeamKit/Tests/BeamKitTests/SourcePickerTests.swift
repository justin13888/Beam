import BeamFFI
import BeamTesting
import Testing

@testable import BeamDetail

/// Which rows of the source picker a viewer can choose.
///
/// `RejectedSource.isChoosable` is the one check the picker's button, the
/// row's styling and warning badge, and `DetailModel.choose(fileId:)` all
/// read, so a row the button enables is never one the model then refuses.
@Suite("Source picker")
struct SourcePickerTests {
    @Test("a file the core did not reject is choosable")
    func unrejectedIsChoosable() {
        #expect(RejectedSource.isChoosable(nil))
    }

    @Test(
        "a file the policy only ranked below another, or the link is slow for, is choosable",
        arguments: [RejectionCause.notBestMatch, .exceedsLink(requiredBps: 75_000_000)])
    func playableIsChoosable(cause: RejectionCause) {
        // The core reports every playable file it did not choose as a
        // rejection, so "has a rejection" is not "cannot play" (#549).
        let rejection = RejectedSource(
            fileId: "file-2",
            reason: .excludedByPolicy,
            cause: cause,
            detail: ""
        )
        #expect(RejectedSource.isChoosable(rejection))
    }

    @Test("a file that is gone is not choosable, though its reason is the policy's")
    func noLongerAvailableIsNotChoosable() {
        let rejection = RejectedSource(
            fileId: "file-2",
            reason: .excludedByPolicy,
            cause: .noLongerAvailable,
            detail: ""
        )
        #expect(!RejectedSource.isChoosable(rejection))
    }

    @Test("a file this device cannot decode is not choosable")
    func undecodableIsNotChoosable() {
        #expect(!RejectedSource.isChoosable(Fixtures.rejection()))
    }
}
