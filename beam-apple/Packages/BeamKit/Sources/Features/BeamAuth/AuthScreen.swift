import AuthenticationServices
import BeamCore
import BeamDesignSystem
import BeamFFI
import BeamModel
import BeamUI
import SwiftUI

/// Connect to a server and sign in.
public struct AuthScreen: View {
    @State private var model: AuthModel
    @State private var browserTask: Task<Void, Never>?
    @State private var serverToRemove: ServerSummary?
    @Environment(\.webAuthenticationSession) private var systemBrowser

    /// Build the screen over a model.
    ///
    /// It has no word of its own for being signed in: the shell hears that from
    /// the core, and replaces this screen.
    public init(model: AuthModel) {
        _model = State(wrappedValue: model)
    }

    public var body: some View {
        Group {
            if case .inSystemBrowser = model.phase {
                browserWaiting
            } else if case .awaitingApproval(let prompt) = model.phase {
                DeviceCodeView(prompt: prompt) { model.cancelSignIn() }
            } else if case .signingIn(let url, let serverId, let fingerprints) = model.phase {
                SignInWebView(
                    url: url,
                    host: url.host() ?? "",
                    trustedFingerprints: fingerprints
                ) { cookie in
                    Task { await model.completeSignIn(serverId: serverId, cookie: cookie) }
                }
                .ignoresSafeArea()
                .overlay(alignment: .topTrailing) {
                    Button("Cancel") { model.cancelSignIn() }
                        .buttonStyle(.glass)
                        .padding()
                }
            } else {
                connectForm
            }
        }
        .task { await model.load() }
        .onChange(of: model.phase) { _, phase in
            if case .inSystemBrowser(let url) = phase { openSystemBrowser(at: url) }
        }
        .sheet(isPresented: .constant(model.pendingTrust != nil)) {
            if let pending = model.pendingTrust {
                TrustPrompt(
                    host: pending.host,
                    details: pending.details,
                    onAccept: { Task { await model.acceptPendingCertificate() } },
                    onReject: { model.rejectPendingCertificate() }
                )
            }
        }
    }

    /// Out of the view's `task`, which would be cancelled if the browser
    /// covering this screen made it disappear.
    private func openSystemBrowser(at url: URL) {
        browserTask = Task {
            await model.signInInSystemBrowser(at: url) { url in
                try await systemBrowser.authenticate(
                    using: url,
                    // The scheme of the one address the server returns a
                    // sign-in to (ADR-0024). The session claims it for as long
                    // as it runs, so Info.plist does not name it.
                    callbackURLScheme: "net.justinchung.beam"
                )
            }
        }
    }

    /// Seen beside the browser on a Mac, and behind it on a phone.
    private var browserWaiting: some View {
        VStack(spacing: BeamTheme.Spacing.regular) {
            Text("Sign in with your browser")
                .font(BeamTheme.Typography.sectionTitle)
            Text("Sign in there, then choose Continue to come back to Beam.")
                .multilineTextAlignment(.center)
            Button("Use a code instead") {
                Task { await model.signInWithCode() }
                browserTask?.cancel()
            }
            .buttonStyle(.glass)
            Button("Cancel") {
                model.cancelSignIn()
                browserTask?.cancel()
            }
            .buttonStyle(.glass)
        }
        .padding(BeamTheme.Spacing.loose)
    }

    private var connectForm: some View {
        VStack(spacing: BeamTheme.Spacing.loose) {
            Spacer()

            Image(systemName: "play.tv")
                .font(.system(size: 64))
                .foregroundStyle(BeamTheme.Colors.accent)

            Text("Connect to Beam")
                .font(BeamTheme.Typography.screenTitle)

            VStack(spacing: BeamTheme.Spacing.compact) {
                TextField("https://beam.example.com", text: $model.address)
                    .textFieldStyle(.plain)
                    .textContentType(.URL)
                    #if os(iOS)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                    #endif
                    .autocorrectionDisabled()
                    .beamGlassPadding()
                    .beamGlassPanel(shape: Capsule())

                Group {
                    Button {
                        Task { await model.connect() }
                    } label: {
                        if model.isConnecting {
                            ProgressView().frame(maxWidth: .infinity)
                        } else {
                            Text("Connect").frame(maxWidth: .infinity)
                        }
                    }
                    .buttonStyle(.glassProminent)

                    Button("Sign in with a code") { Task { await model.connectWithCode() } }
                        .buttonStyle(.glass)
                }
                .disabled(
                    model.isConnecting
                        || model.address.trimmingCharacters(in: .whitespaces).isEmpty
                )
            }
            .frame(maxWidth: 420)

            if case .failed(let message) = model.phase {
                Label(message, systemImage: "exclamationmark.triangle")
                    .font(.footnote)
                    .foregroundStyle(BeamTheme.Colors.caution)
                    .multilineTextAlignment(.center)
            }

            if !model.servers.isEmpty {
                knownServers
            }

            Spacer()
        }
        .padding(BeamTheme.Spacing.loose)
    }

    private var knownServers: some View {
        VStack(alignment: .leading, spacing: BeamTheme.Spacing.small) {
            Text("Known servers")
                .font(BeamTheme.Typography.sectionTitle)
            ForEach(model.servers, id: \.id) { server in
                HStack(spacing: BeamTheme.Spacing.small) {
                    signInButton(for: server)
                    Button {
                        Task { await model.signInWithCode(to: server) }
                    } label: {
                        Image(systemName: "number")
                    }
                    .buttonStyle(.glass)
                    .accessibilityLabel("Sign in to \(server.displayName) with a code")
                    Button(role: .destructive) {
                        serverToRemove = server
                    } label: {
                        Image(systemName: "trash")
                    }
                    .buttonStyle(.glass)
                    .accessibilityLabel("Remove \(server.displayName)")
                }
                .disabled(model.isConnecting)
            }
        }
        .frame(maxWidth: 420)
        .confirmationDialog(
            "Remove this server?",
            isPresented: Binding(
                get: { serverToRemove != nil },
                set: { if !$0 { serverToRemove = nil } }
            ),
            titleVisibility: .visible,
            presenting: serverToRemove
        ) { server in
            Button("Remove \(server.displayName)", role: .destructive) {
                Task { await model.remove(server) }
            }
        } message: { _ in
            Text(
                """
                This device forgets its sign-in and any certificate you \
                accepted for it, and deletes its downloads.
                """
            )
        }
    }

    private func signInButton(for server: ServerSummary) -> some View {
        Button {
            Task { await model.signIn(to: server) }
        } label: {
            HStack {
                VStack(alignment: .leading) {
                    Text(server.displayName).font(.headline)
                    Text(server.baseUrl)
                        .font(.caption)
                        .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
                }
                Spacer()
                Image(systemName: "chevron.right").font(.footnote)
            }
            .beamGlassPadding()
            .beamGlassPanel(interactive: true)
        }
        .buttonStyle(.plain)
    }
}
