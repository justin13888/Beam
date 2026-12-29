import BeamFFI
import Foundation
import Testing
import os

@testable import BeamPlayback

/// What a demuxer is given while the reads behind it are made ahead, fail and
/// are made again.
@Suite("Buffered byte source")
struct BufferedByteSourceTests {
    private static let chunk = Int(BufferedByteSource.chunkBytes)

    @Test("a read is the bytes asked for, whichever pieces they come from")
    func readsAcrossPieces() throws {
        let file = Self.file(chunks: 3, extra: 100)
        let source = BufferedByteSource { MeteredByteSource(ScriptedServer(file)) }
        defer { source.close() }

        #expect(source.len() == UInt64(file.count))
        for (offset, length) in [(0, 10), (Self.chunk - 5, 10), (file.count - 7, 7)] {
            let read = try source.readAt(offset: UInt64(offset), length: UInt32(length))
            #expect(read == file.subdata(in: offset..<(offset + length)))
        }
        #expect(throws: ByteSourceError.self) {
            try source.readAt(offset: UInt64(file.count - 1), length: 2)
        }
    }

    @Test("reading ahead stops at the goal, asking for more at a time as it goes")
    func readsAheadToTheGoal() async {
        let server = ScriptedServer(Self.file(chunks: 20))
        let source = BufferedByteSource(readingAhead: 8 * BufferedByteSource.chunkBytes) {
            MeteredByteSource(server)
        }
        defer { source.close() }

        await eventuallyOffMain { source.held?.bytes == 9 * BufferedByteSource.chunkBytes }

        #expect(
            server.reads().map { Int($0.upperBound - $0.lowerBound) / Self.chunk } == [
                1, 1, 2, 4, 1,
            ])
        #expect(source.held?.isRest == false)
    }

    @Test("a failed read keeps what is held, and is made again from the same place")
    func failedReadIsMadeAgain() async throws {
        let file = Self.file(chunks: 2)
        let server = ScriptedServer(file)
        let source = BufferedByteSource { MeteredByteSource(server) }
        defer { source.close() }
        _ = try source.readAt(offset: 0, length: 10)

        server.fail(with: .noAnswer)
        let waiting = Task.detached {
            try source.readAt(offset: BufferedByteSource.chunkBytes, length: 10)
        }
        await eventuallyOffMain { source.state == .failed(.noAnswer) }
        #expect(source.held?.bytes == 0, "the reader is past what is held")
        let asked = server.reads().count
        #expect(source.lastingFailure == nil)

        server.fail(with: nil)
        source.retry()

        #expect(try await waiting.value == file.subdata(in: Self.chunk..<(Self.chunk + 10)))
        #expect(source.state == .going)
        #expect(server.reads().count == asked + 1)
        #expect(server.reads().last == server.reads().dropLast().last, "read somewhere else")
        #expect(try source.readAt(offset: 0, length: 10) == file.prefix(10))
    }

    @Test("closing lets a waiting reader go")
    func closingEndsTheWait() async throws {
        let server = ScriptedServer(Self.file(chunks: 2))
        server.fail(with: .serverError)
        let source = BufferedByteSource { MeteredByteSource(server) }
        let waiting = Task.detached { try source.readAt(offset: 0, length: 10) }
        await eventuallyOffMain { source.state == .failed(.serverError) }

        source.close()

        await #expect(throws: ByteSourceError.self) { try await waiting.value }
    }

    @Test("a file that cannot be read is not waited for")
    func lastingFailureIsSaid() {
        let failure = PlaybackFailure(message: "This file could not be read.")
        let source = BufferedByteSource { throw failure }

        #expect(throws: ByteSourceError.self) { try source.readAt(offset: 0, length: 10) }
        #expect(source.lastingFailure == failure)
    }

    /// Bytes that do not repeat at the length of a piece.
    private static func file(chunks: Int, extra: Int = 0) -> Data {
        Data((0..<(chunks * chunk + extra)).map { UInt8(truncatingIfNeeded: $0 % 251) })
    }
}

/// `eventually`, for what happens on a thread of its own: there is nothing on
/// the main actor to yield to.
private func eventuallyOffMain(_ condition: @Sendable () -> Bool) async {
    for _ in 0..<10_000_000 {
        if condition() { return }
        await Task.yield()
    }
    Issue.record("the condition never held")
}

/// A server with one file, which fails when told to.
private final class ScriptedServer: ByteSource, Sendable {
    private struct State {
        var reads: [Range<UInt64>] = []
        var failure: ReadFailure?
    }

    private let file: Data
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(_ file: Data) { self.file = file }

    func fail(with failure: ReadFailure?) { state.withLock { $0.failure = failure } }

    /// Every read asked for, in order.
    func reads() -> [Range<UInt64>] { state.withLock { $0.reads } }

    func len() -> UInt64 { UInt64(file.count) }

    func readAt(offset: UInt64, length: UInt32) throws -> Data {
        let failure = state.withLock { state in
            state.reads.append(offset..<(offset + UInt64(length)))
            return state.failure
        }
        if let failure { throw PlaybackFailure(message: "no", readFailure: failure) }
        return file.subdata(in: Int(offset)..<(Int(offset) + Int(length)))
    }
}
