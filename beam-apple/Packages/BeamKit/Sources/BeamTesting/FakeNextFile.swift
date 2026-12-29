import BeamFFI
import BeamPlayback

/// Remembers which file was to be opened ahead of time, and reads nothing.
@MainActor
public final class FakeNextFile: NextFilePreparing {
    /// What is prepared now.
    public private(set) var held: (item: PlaybackItem, fileId: String, grant: MediaGrant?)?
    /// How many times something was prepared.
    public private(set) var preparations = 0

    /// Nothing prepared.
    public init() {}

    public func prepare(_ item: PlaybackItem, fileId: String, grant: MediaGrant?) {
        preparations += 1
        held = (item, fileId, grant)
    }

    public func grant(for fileId: String) -> MediaGrant? {
        held?.fileId == fileId ? held?.grant : nil
    }

    public func drop() { held = nil }
}
