import BeamFFI
import CoreGraphics
import Foundation
import ImageIO
import Observation

/// The pictures shown while the viewer looks for a moment.
///
/// Nothing is fetched until one is asked for, and no sheet is fetched twice: a
/// viewer scrubs to and fro over the same few minutes.
@MainActor
@Observable
final class ScrubPreviews {
    /// The picture of the moment last asked for, once its sheet is here.
    private(set) var picture: CGImage?

    /// Every sheet asked for, empty until it arrives.
    @ObservationIgnored private var sheets: [String: Data] = [:]
    /// The sheet last cut from. The only one kept decoded, which takes many
    /// times the room.
    @ObservationIgnored private var decoded: (address: String, image: CGImage)?
    @ObservationIgnored private var wanted: (tile: TrickplayTile, sheets: Trickplay)?
    /// The last fetch, for a test to await.
    @ObservationIgnored private(set) var pendingFetch: Task<Void, Never>?

    /// Show the picture `offsetMs` into the file `trickplay` is of, or none.
    ///
    /// - Parameter fetch: gets a sheet the first time it is needed.
    func show(
        _ trickplay: Trickplay?,
        at offsetMs: Int64,
        fetch: @escaping @Sendable (URL) async throws -> Data
    ) {
        if let trickplay, let tile = trickplayTile(trickplay: trickplay, positionMs: offsetMs) {
            wanted = (tile: tile, sheets: trickplay)
        } else {
            wanted = nil
        }
        draw()
        guard let address = wanted?.tile.sheetUrl, sheets[address] == nil,
            let url = URL(string: address)
        else {
            return
        }
        sheets[address] = Data()
        pendingFetch = Task { [weak self] in
            guard let data = try? await fetch(url), let self else { return }
            self.sheets[address] = data
            self.draw()
        }
    }

    /// The viewer has let go.
    func hide() {
        wanted = nil
        picture = nil
    }

    private func draw() {
        guard let wanted, let sheet = sheet(at: wanted.tile.sheetUrl) else {
            picture = nil
            return
        }
        let width = Int(wanted.sheets.tileWidth)
        let height = Int(wanted.sheets.tileHeight)
        picture = sheet.cropping(
            to: CGRect(
                x: Int(wanted.tile.column) * width,
                y: Int(wanted.tile.row) * height,
                width: width,
                height: height
            )
        )
    }

    private func sheet(at address: String) -> CGImage? {
        if let decoded, decoded.address == address { return decoded.image }
        guard let data = sheets[address], !data.isEmpty,
            let source = CGImageSourceCreateWithData(data as CFData, nil),
            let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else {
            return nil
        }
        decoded = (address, image)
        return image
    }
}
