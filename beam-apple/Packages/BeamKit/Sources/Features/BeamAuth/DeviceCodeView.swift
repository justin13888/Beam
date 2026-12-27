import BeamDesignSystem
import BeamFFI
import SwiftUI

/// The code to approve on another device (ADR-0017), while the viewer does.
///
/// Needs no browser on this device, so it is the sign-in a TV can use too.
struct DeviceCodeView: View {
    let prompt: DeviceLoginPrompt
    let onCancel: () -> Void

    var body: some View {
        VStack(spacing: BeamTheme.Spacing.regular) {
            Text("Approve this device")
                .font(BeamTheme.Typography.sectionTitle)
            Text(
                """
                On any device, open \(prompt.verificationUri) and enter this code. \
                Beam continues here once you have.
                """
            )
            .multilineTextAlignment(.center)
            Text(prompt.userCode)
                .font(.largeTitle.monospaced().bold())
                #if !os(tvOS)
            .textSelection(.enabled)
                #endif
                // Read letter by letter, as it has to be typed.
                .speechSpellsOutCharacters()
            ProgressView()
            Button("Cancel", action: onCancel)
                .buttonStyle(.glass)
        }
        .frame(maxWidth: 420)
        .padding(BeamTheme.Spacing.loose)
    }
}
