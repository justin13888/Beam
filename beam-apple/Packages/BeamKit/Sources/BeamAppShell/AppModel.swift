import BeamCore
import BeamFFI
import BeamModel
import BeamPlayback
import BeamPlayer
import Foundation
import SwiftUI

/// The state the whole app shares: who is signed in, what is playing, and
/// where each tab has navigated to.
///
/// One model rather than state scattered across screens, because the player is
/// presented from four of them and the downloads coordinator is read by three.
/// Mirrors `beam-android`'s `MainViewModel` plus the shell's own back stacks.
@MainActor
@Observable
public final class AppModel {
    /// Whether a signed-in server is selected.
    public private(set) var isSignedIn = false
    /// Whose place `paths` and `player` hold.
    @ObservationIgnored private var viewer: Viewer?
    /// Whether the launch restore has finished.
    public private(set) var hasRestored = false
    /// The tab or sidebar item showing.
    public var selectedTab: TopLevelDestination = .home
    /// One navigation stack per tab, so switching tabs preserves each one's
    /// place -- which is what people expect and what a single shared stack
    /// cannot do.
    public var paths: [TopLevelDestination: NavigationPath] = [:]
    /// What the player is showing, if anything.
    public var player: PlayerPresentation?

    /// How many times a player has closed.
    public private(set) var playbacksFinished = 0

    /// The service graph.
    public let services: ServiceContainer
    /// Offline downloads, which every window shares.
    public let downloads: DownloadCoordinator
    /// The network the device is on.
    public let network: any NetworkAvailability
    /// The opening of the next episode, which outlives the player of this one.
    private let nextFile = NextFile()

    /// Build the shell over a service graph and the app's downloads.
    public init(
        services: ServiceContainer,
        downloads: DownloadCoordinator,
        network: any NetworkAvailability = NetworkPath()
    ) {
        self.services = services
        self.downloads = downloads
        self.network = network
    }

    /// Restore the registry and tell the core what this device is and can
    /// decode.
    ///
    /// The profile must be pushed before anything is browsed: the core refuses
    /// to select a source without one, so a screen that loaded first would
    /// report every title as unplayable.
    public func start() async {
        let servers = (try? await services.servers.restore()) ?? []
        apply(servers)
        services.telemetry.setClientKind(Self.clientKind)
        services.playback.setDeviceProfile(
            DeviceProfileFactory.make(
                allowSoftwareDecode: services.currentPreferences.allowSoftwareDecode
            )
        )
        hasRestored = true
    }

    /// Apply a preferences change everywhere it has an effect.
    ///
    /// The device profile is rebuilt because `allowSoftwareDecode` changes
    /// which sources the core will offer, and a preference that only took
    /// effect on the next launch would look broken.
    public func update(preferences: UserPreferences) {
        services.update(preferences)
        services.playback.setDeviceProfile(
            DeviceProfileFactory.make(allowSoftwareDecode: preferences.allowSoftwareDecode)
        )
        downloads.setAllowsCellular(preferences.allowCellularDownloads)
    }

    /// Follow the core's announcements of who is signed in, until the calling
    /// task is cancelled.
    ///
    /// The only way `isSignedIn` changes after launch. A session the server
    /// refuses on any call is announced like a sign-out is, so no screen has to
    /// notice one.
    public func followServers() async {
        for await servers in services.servers.serverUpdates() {
            apply(servers)
        }
    }

    /// Show what `servers` says about who is signed in.
    private func apply(_ servers: [ServerSummary]) {
        let active = servers.first(where: \.isActive)
        switch active?.state {
        case .authenticated(let user):
            let current = Viewer(serverId: active?.id, userId: user.id)
            if let viewer, viewer != current { forgetPlace() }
            viewer = current
            isSignedIn = true
        case .expired, .awaitingLogin:
            // Asked back in rather than signed out: what they were doing is
            // still there once they are, unless it was on another server.
            if viewer?.serverId != active?.id { forgetPlace() }
            isSignedIn = false
        case .loggedOut, nil:
            forgetPlace()
            isSignedIn = false
        }
    }

    /// Leave nothing of one viewer's place for the next.
    private func forgetPlace() {
        viewer = nil
        paths = [:]
        player = nil
    }

    /// Forget a server on this device: its session, the certificates accepted
    /// for it and its downloads.
    ///
    /// The downloads go even when the rest could not be erased from storage.
    /// The core forgets the server before it writes anything, so keeping them
    /// could leave them behind under a server nothing lists.
    public func remove(_ server: ServerSummary) async throws {
        do {
            try await services.servers.removeServer(id: server.id)
        } catch {
            await downloads.removeDownloads(serverId: server.id)
            throw error
        }
        await downloads.removeDownloads(serverId: server.id)
    }

    /// Push a route onto the current tab's stack.
    public func navigate(to route: Route) {
        paths[selectedTab, default: NavigationPath()].append(route)
    }

    /// Present the player.
    ///
    /// - Parameter isSourcePicked: whether the viewer chose this file over the
    ///   core's pick, so that nothing switches away from it.
    /// - Parameter isStatsOpen: whether the stats were open over the episode
    ///   before this one, and so stay open.
    public func play(
        _ request: PlaybackRequest,
        isSourcePicked: Bool = false,
        isStatsOpen: Bool = false
    ) {
        player = PlayerPresentation(
            request: request,
            isSourcePicked: isSourcePicked,
            isStatsOpen: isStatsOpen
        )
    }

    /// Present the player again with the `episode` that follows what
    /// `presentation` shows.
    ///
    /// - Parameter isStatsOpen: whether the stats are open now, and so stay
    ///   open.
    func playNext(
        _ episode: EpisodeSummary,
        after presentation: PlayerPresentation,
        isStatsOpen: Bool
    ) {
        guard let fileId = episode.fileId else { return }
        play(
            PlaybackRequest(
                fileId: fileId,
                mediaId: presentation.request.mediaId,
                episodeId: episode.id,
                title: presentation.request.title,
                subtitle: "Episode \(episode.episodeNumber) - \(episode.title)"
            ),
            isStatsOpen: isStatsOpen
        )
    }

    /// The session that plays what `presentation` shows.
    func playerModel(for presentation: PlayerPresentation) -> PlayerModel {
        PlayerModel(
            request: presentation.request,
            services: playerServices,
            isSourcePinned: presentation.isSourcePicked,
            isStatsOpen: presentation.isStatsOpen,
            autoplayNextEpisode: services.currentPreferences.autoplayNextEpisode,
            skips: services.currentPreferences.skips,
            quality: services.currentPreferences.quality
        )
    }

    /// Note that a player has reported where it ended, so what a page says
    /// about it can be read again.
    public func finishedPlaying() {
        playbacksFinished += 1
        // Unless the next episode is what comes after it.
        if player == nil { nextFile.drop() }
    }

    /// What a player needs from this app: its services, both engines, and
    /// whatever has been downloaded.
    public var playerServices: PlayerServices {
        PlayerServices(
            playback: services.playback,
            catalog: services.catalog,
            telemetry: services.telemetry,
            network: network,
            makeEngine: { [nextFile] kind in
                switch kind {
                case .avPlayer:
                    let engine = AVPlayerEngine()
                    engine.nextFile = nextFile
                    return engine
                case .sampleBuffer:
                    let engine = SampleBufferEngine()
                    engine.nextFile = nextFile
                    return engine
                }
            },
            // Preferred over the network for the same file, so playing
            // something already on disk never depends on the server -- which is
            // the whole point of having downloaded it.
            downloadedFile: { [downloads] in downloads.localURL(for: $0) },
            nextFile: nextFile
        )
    }

    /// The kind of client playback telemetry comes from.
    private static var clientKind: TelemetryClientKind {
        #if os(macOS)
        .appleMacos
        #elseif os(tvOS)
        .appleTvos
        #else
        .appleIos
        #endif
    }

    /// Someone signed in to a server.
    private struct Viewer: Equatable {
        let serverId: String?
        let userId: String
    }
}
