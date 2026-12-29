import BeamFFI
import Foundation

#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// What happened since playback was asked for, for a viewer to copy.
///
/// The core turns it into text, and has no field for a title or an address.
struct PlaybackLog {
    /// When playback was asked for, on the player's clock.
    var beganMs: UInt64
    /// When the first picture came, since then.
    var firstPictureMs: UInt64?
    var stalls: [ReportedStall] = []
    /// Failed reads tried again.
    var retries: UInt32 = 0
    /// Why the player gave up, where it did.
    var stopped: StopCause?

    /// The app and the system it runs on.
    static var client: String {
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
        let system = ProcessInfo.processInfo.operatingSystemVersion
        #if os(iOS)
        let name = "iOS"
        #else
        let name = "macOS"
        #endif
        let release = "\(system.majorVersion).\(system.minorVersion).\(system.patchVersion)"
        return "Beam \(version ?? "unknown"), \(name) \(release)"
    }
}

/// The clipboard, whichever system has it.
@MainActor
enum Clipboard {
    static func copy(_ text: String) {
        #if os(iOS)
        UIPasteboard.general.string = text
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
    }
}
