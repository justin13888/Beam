import AVFoundation
import BeamFFI
import Foundation

/// Reads the beginning of a file that will be played next, and keeps it until
/// it is.
///
/// Outlives the player that asks for it: the next episode is another player.
@MainActor
public protocol NextFilePreparing: AnyObject {
    /// Start reading the opening of `item`, which is the file `fileId`, in
    /// place of any other. Nothing plays, and nothing is reported.
    func prepare(_ item: PlaybackItem, fileId: String, grant: MediaGrant?)
    /// The grant the opening of `fileId` was read with. What was read is only
    /// used where the file is opened with the same one.
    func grant(for fileId: String) -> MediaGrant?
    /// Stop reading, and let go of what was read.
    func drop()
}

/// The next file, opened the way the engine that will play it does.
@MainActor
public final class NextFile: NextFilePreparing {
    private enum Opening {
        case asset(OpenedAsset, loading: Task<Void, Never>)
        case source(BufferedByteSource)
    }

    private struct Held {
        let fileId: String
        let url: URL
        let grant: MediaGrant?
        let opening: Opening
    }

    private var held: Held?

    /// Nothing prepared.
    public init() {}

    public func prepare(_ item: PlaybackItem, fileId: String, grant: MediaGrant?) {
        drop()
        let opening: Opening
        switch EngineSelector.engine(for: item) {
        case .avPlayer:
            let opened = OpenedAsset(item)
            // AVFoundation decides how much of the file these take: its
            // header, wherever in the file that is.
            let loading = Task {
                _ = try? await opened.asset.load(.isPlayable, .duration, .tracks)
            }
            opening = .asset(opened, loading: loading)
        case .sampleBuffer:
            opening = .source(.over(item, readingAhead: preloadOpeningBytes()))
        }
        held = Held(fileId: fileId, url: item.url, grant: grant, opening: opening)
    }

    public func grant(for fileId: String) -> MediaGrant? {
        held?.fileId == fileId ? held?.grant : nil
    }

    public func drop() {
        switch held?.opening {
        case .asset(let opened, let loading):
            loading.cancel()
            opened.asset.cancelLoading()
        case .source(let source):
            source.close()
        case nil:
            break
        }
        held = nil
    }

    /// The asset opened for `url`, which is then the caller's.
    func takeAsset(for url: URL) -> OpenedAsset? {
        guard let held, held.url == url, case .asset(let opened, _) = held.opening else {
            return nil
        }
        self.held = nil
        return opened
    }

    /// The source opened for `url`, which is then the caller's to close.
    func takeSource(for url: URL) -> BufferedByteSource? {
        guard let held, held.url == url, case .source(let source) = held.opening else {
            return nil
        }
        self.held = nil
        return source
    }
}
