import BeamFFI
import Foundation

/// Reads a file ahead of the demuxer, and keeps it from hearing of a read that
/// failed.
///
/// The demuxer asks for a little at a time and waits for each answer, so over
/// a distant link it would be held up by every round trip. This asks for what
/// comes next before it is wanted, and for more at a time the longer it has
/// been reading on: a seek starts small again.
///
/// When a read fails, what has been read is still handed out, and a reader that
/// needs more is made to wait. Reading goes on from the same place when
/// ``retry()`` says so, and only ``close()`` or a failure no retry would mend
/// makes a reader give up.
final class BufferedByteSource: ByteSource, @unchecked Sendable {
    /// What is in hand from where the demuxer reads.
    struct Held: Equatable {
        /// How many bytes follow on.
        var bytes: UInt64
        /// The size of the file.
        var total: UInt64
        /// Whether that is all there is to its end.
        var isRest: Bool
    }

    /// The unit it is kept in.
    static let chunkBytes: UInt64 = 256 * 1024
    /// The most asked for at once, in chunks.
    private static let longestRun: UInt64 = 16
    /// How many chunks are kept whatever the goal: the opening of a file read
    /// ahead of time, and the few places a demuxer visits as it opens one.
    private static let leastKept = 24

    private let open: @Sendable () throws -> MeteredByteSource
    /// Guards everything below, and is signalled whenever any of it changes.
    private let condition = NSCondition()
    private var source: MeteredByteSource?
    private var total: UInt64?
    private var chunks: [UInt64: Data] = [:]
    /// The first and last chunk of the read under way, or of the last one.
    private var wanted: ClosedRange<UInt64> = 0...0
    private var chunksAhead: UInt64
    private var reading = ReadState.going
    private var failure: PlaybackFailure?
    private var isClosed = false
    private var onChange: (@Sendable () -> Void)?

    /// Read from what `open` opens, which blocks and may fail like any read.
    init(
        readingAhead bytes: UInt64 = 0,
        open: @escaping @Sendable () throws -> MeteredByteSource
    ) {
        self.open = open
        self.chunksAhead = bytes / Self.chunkBytes
        DispatchQueue(label: "net.justinchung.beam.read-ahead", qos: .userInitiated).async {
            self.fetch()
        }
    }

    /// Read `item` from its server.
    static func over(
        _ item: PlaybackItem,
        readingAhead bytes: UInt64 = 0
    ) -> BufferedByteSource {
        BufferedByteSource(readingAhead: bytes) {
            let http = try HTTPByteSource(
                url: item.url,
                headers: item.headers,
                evaluator: CertificateTrustEvaluator(
                    trustedFingerprints: item.trustedFingerprints,
                    pinnedHost: item.pinnedHost
                )
            )
            return MeteredByteSource(http)
        }
    }

    // MARK: - For the engine

    /// How the reading goes.
    var state: ReadState { condition.withLock { reading } }

    /// Why nothing more can be read, where a retry would not mend it.
    var lastingFailure: PlaybackFailure? { condition.withLock { failure } }

    /// What the connection delivered over the latest request.
    var bitsPerSecond: Double? { condition.withLock { source }?.bitsPerSecond }

    /// What is in hand from where the demuxer reads; `nil` before the file has
    /// been opened.
    var held: Held? {
        condition.withLock {
            guard let total else { return nil }
            var end = wanted.lowerBound
            while chunks[end] != nil { end += 1 }
            let start = wanted.lowerBound * Self.chunkBytes
            let reached = min(end * Self.chunkBytes, total)
            return Held(
                bytes: reached > start ? reached - start : 0,
                total: total,
                isRest: reached == total
            )
        }
    }

    /// Call `action` when ``state`` has changed other than by ``retry()``, from
    /// any thread.
    func onStateChange(_ action: @escaping @Sendable () -> Void) {
        condition.withLock { onChange = action }
    }

    /// Read this far ahead from now on.
    func readAhead(_ bytes: UInt64) {
        condition.withLock {
            chunksAhead = bytes / Self.chunkBytes
            condition.broadcast()
        }
    }

    /// Make the read that failed again.
    func retry() {
        condition.withLock {
            guard case .failed = reading else { return }
            reading = .retrying
            condition.broadcast()
        }
    }

    /// Stop reading, and let go of whoever waits for a read.
    func close() {
        condition.withLock {
            isClosed = true
            onChange = nil
            condition.broadcast()
        }
    }

    // MARK: - For the demuxer

    /// Blocks until the file has been opened; 0 where it never will be.
    func len() -> UInt64 {
        condition.withLock { waitForTotal() ?? 0 }
    }

    /// Blocks until the bytes are here.
    func readAt(offset: UInt64, length: UInt32) throws -> Data {
        guard length > 0 else { return Data() }
        condition.lock()
        defer { condition.unlock() }
        guard let total = waitForTotal() else { throw Self.closed }
        let end = offset + UInt64(length)
        guard end <= total else {
            throw ByteSourceError.OutOfBounds(offset: offset, length: UInt64(length))
        }

        wanted = (offset / Self.chunkBytes)...((end - 1) / Self.chunkBytes)
        condition.broadcast()
        var bytes = Data(capacity: Int(length))
        for index in wanted {
            while chunks[index] == nil {
                if isClosed { throw Self.closed }
                condition.wait()
            }
            guard let chunk = chunks[index] else { throw Self.closed }
            let start = index * Self.chunkBytes
            let from = Int(max(offset, start) - start)
            let to = Int(min(end, start + Self.chunkBytes) - start)
            bytes.append(chunk.subdata(in: from..<to))
        }
        return bytes
    }

    private static var closed: ByteSourceError { .Unavailable(detail: "no longer read") }

    /// Call only with `condition` held.
    private func waitForTotal() -> UInt64? {
        while total == nil, !isClosed { condition.wait() }
        return total
    }

    // MARK: - Fetching

    /// Fetch what is wanted next for as long as this is open.
    private func fetch() {
        while let run = nextRun() {
            let read = Result { try load(run) }
            let changed: (@Sendable () -> Void)? = condition.withLock {
                let before = reading
                switch read {
                case .success(let data): keep(data, from: run)
                case .failure(let error): note(PlaybackFailure.from(error))
                }
                condition.broadcast()
                return reading == before ? nil : onChange
            }
            changed?()
        }
    }

    /// Blocks until there is something to fetch; `nil` once closed.
    private func nextRun() -> ClosedRange<UInt64>? {
        condition.lock()
        defer { condition.unlock() }
        while !isClosed {
            if let run = missingRun() { return run }
            condition.wait()
        }
        return nil
    }

    /// The first chunks that are wanted and not here. Call only with
    /// `condition` held.
    private func missingRun() -> ClosedRange<UInt64>? {
        if case .failed = reading { return nil }
        guard let total else { return 0...0 }
        let last = (total - 1) / Self.chunkBytes
        let start = wanted.lowerBound
        let end = min(last, max(wanted.upperBound, start + chunksAhead))
        guard start <= end, let first = (start...end).first(where: { chunks[$0] == nil }) else {
            return nil
        }
        // As much again as is in hand, so that a reader who has just moved is
        // not kept waiting for more than it asked for.
        let most = min(max(first - start, 1), Self.longestRun)
        var through = first
        while through < end, through - first + 1 < most, chunks[through + 1] == nil {
            through += 1
        }
        return first...through
    }

    private func load(_ run: ClosedRange<UInt64>) throws -> Data {
        let source = try opened()
        let start = run.lowerBound * Self.chunkBytes
        let end = min((run.upperBound + 1) * Self.chunkBytes, source.len())
        return try source.readAt(offset: start, length: UInt32(end - start))
    }

    private func opened() throws -> MeteredByteSource {
        if let source = condition.withLock({ source }) { return source }
        let opened = try open()
        let length = opened.len()
        guard length > 0 else { throw PlaybackFailure(message: "This file is empty.") }
        condition.withLock {
            source = opened
            total = length
            condition.broadcast()
        }
        return opened
    }

    /// Call only with `condition` held.
    private func keep(_ data: Data, from run: ClosedRange<UInt64>) {
        reading = .going
        for (place, index) in run.enumerated() {
            let start = place * Int(Self.chunkBytes)
            let end = min(start + Int(Self.chunkBytes), data.count)
            chunks[index] = data.subdata(in: start..<end)
        }

        // The farthest from the viewer goes first.
        let near = wanted.lowerBound...max(wanted.upperBound, wanted.lowerBound + chunksAhead)
        let most = max(Self.leastKept, Int(chunksAhead) + 4)
        let spare = chunks.keys.filter { !near.contains($0) }
            .sorted { Self.distance($0, near.lowerBound) > Self.distance($1, near.lowerBound) }
        for index in spare.prefix(max(0, chunks.count - most)) { chunks[index] = nil }
    }

    private static func distance(_ one: UInt64, _ other: UInt64) -> UInt64 {
        one > other ? one - other : other - one
    }

    /// Call only with `condition` held.
    private func note(_ failure: PlaybackFailure) {
        if let readFailure = failure.readFailure {
            reading = .failed(readFailure)
        } else {
            self.failure = failure
            isClosed = true
        }
    }
}
