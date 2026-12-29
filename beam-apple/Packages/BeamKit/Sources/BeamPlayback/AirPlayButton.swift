#if os(iOS)
import AVKit
import SwiftUI

/// The system's AirPlay picker, as a button.
///
/// On a Mac the platform's own player view has one already.
public struct AirPlayButton: UIViewRepresentable {
    /// The picker, putting televisions before speakers.
    public init() {}

    public func makeUIView(context: Context) -> AVRoutePickerView {
        let view = AVRoutePickerView()
        view.prioritizesVideoDevices = true
        view.tintColor = .white
        return view
    }

    public func updateUIView(_ view: AVRoutePickerView, context: Context) {}
}
#endif
