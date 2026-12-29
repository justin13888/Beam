import BeamFFI
import Foundation
import Testing

@testable import BeamPlayback

/// Reading the length of a stream out of a range response.
@Suite("HTTP byte source")
struct ByteSourceTests {
    @Test("the total comes out of Content-Range")
    func parsesTotal() {
        #expect(HTTPByteSource.total(fromContentRange: "bytes 0-0/12345") == 12345)
        #expect(HTTPByteSource.total(fromContentRange: "bytes 100-199/4294967296") == 4_294_967_296)
    }

    @Test("an unknown total is refused rather than guessed")
    func unknownTotalIsRefused() {
        // "*" is legal and means the server will not say. A demuxer cannot
        // seek without a length, and inventing one would turn every seek past
        // the guess into a corrupt-file report.
        #expect(HTTPByteSource.total(fromContentRange: "bytes 0-0/*") == nil)
        #expect(HTTPByteSource.total(fromContentRange: "bytes 0-0") == nil)
        #expect(HTTPByteSource.total(fromContentRange: "") == nil)
    }

    @Test("the connection is measured by the latest read that brought something")
    func measuresTheConnection() throws {
        let clock = StepClock()
        let source = MeteredByteSource(SlowSource(clock: clock), now: { clock.seconds })
        #expect(source.bitsPerSecond == nil)

        #expect(try source.readAt(offset: 0, length: 1000).count == 1000)
        #expect(source.bitsPerSecond == 4000)

        #expect(throws: ByteSourceError.self) { try source.readAt(offset: 5000, length: 1) }
        #expect(source.bitsPerSecond == 4000)
        #expect(source.len() == 5000)
    }
}

/// A clock that moves only when told to. Used from one thread.
private final class StepClock: @unchecked Sendable {
    var seconds = 0.0
}

/// 5000 bytes, of which any read takes two seconds.
private final class SlowSource: ByteSource, @unchecked Sendable {
    private let clock: StepClock

    init(clock: StepClock) { self.clock = clock }

    func len() -> UInt64 { 5000 }

    func readAt(offset: UInt64, length: UInt32) throws -> Data {
        clock.seconds += 2
        guard offset + UInt64(length) <= len() else {
            throw ByteSourceError.OutOfBounds(offset: offset, length: UInt64(length))
        }
        return Data(count: Int(length))
    }
}
