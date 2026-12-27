import BeamAppShell
import BeamCore
import BeamPlayback
import SwiftUI

#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// The app, on every platform it runs on.
///
/// One entry point for both targets rather than two that drift: the shell
/// already branches where iOS and macOS genuinely differ (a tab bar against a
/// sidebar, a cover against a window), and everything else is identical.
@main
struct BeamApp: App {
    #if os(macOS)
    @NSApplicationDelegateAdaptor(BeamAppDelegate.self) private var delegate
    #else
    @UIApplicationDelegateAdaptor(BeamAppDelegate.self) private var delegate
    #endif

    var body: some Scene {
        WindowGroup {
            BeamRootView(services: delegate.services, downloads: delegate.downloads)
        }
        #if os(macOS)
        .defaultSize(width: 1280, height: 820)
        .commands {
            // Replace the New Item command: there is nothing to create,
            // and leaving it would put a menu item there that does nothing.
            CommandGroup(replacing: .newItem) {}
        }
        #endif
    }
}

/// What the app has one of, however many windows are open -- and with none
/// open, when the system starts it in the background for a finished download.
@MainActor
final class BeamAppDelegate: NSObject {
    /// The production service graph, which owns the one `BeamClient`.
    private(set) lazy var services = ServiceContainer.live()

    /// Offline downloads: the system allows one session to run them on.
    private(set) lazy var downloads = DownloadCoordinator(
        downloads: services.downloads,
        servers: services.servers,
        allowsCellular: services.currentPreferences.allowCellularDownloads
    )

    /// Set off what runs for as long as the app does.
    private func begin() {
        Task { [services] in await ProgressFlusher(services: services).run() }
        Task { [downloads] in await downloads.restore() }
    }
}

#if os(macOS)
extension BeamAppDelegate: NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        begin()
    }
}
#else
extension BeamAppDelegate: UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        begin()
        return true
    }

    func application(
        _ application: UIApplication,
        handleEventsForBackgroundURLSession identifier: String,
        completionHandler: @escaping () -> Void
    ) {
        downloads.handleBackgroundEvents(forSession: identifier, completion: completionHandler)
    }
}
#endif
