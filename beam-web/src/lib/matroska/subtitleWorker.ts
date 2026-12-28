/**
 * Draws one subtitle track onto a canvas, away from the page: what a file asks
 * to have drawn may be made to take for ever, and here it holds up neither the
 * page nor the reading of the film (ADR-0027).
 *
 * It asks for the file's fonts itself, for the same reason: the demuxer's
 * worker would read nothing else meanwhile.
 */
import moduleUrl from "./beam_demux.wasm?url";
import { Demuxer } from "./demuxer";
import type { SubtitleRequest, SubtitleResponse } from "./drawnSubtitles";
import { loadModule } from "./loadModule";
import { type PictureTrack, pictureTrack, type Screen } from "./pictures";
import type { MatroskaFile } from "./protocol";
import { RangeReader, requestRangesOf } from "./rangeReader";

const scope = self as unknown as {
	onmessage: ((event: MessageEvent<SubtitleRequest>) => void) | null;
	postMessage(message: SubtitleResponse): void;
};

type Start = Extract<SubtitleRequest, { type: "start" }>;
type Draw = Extract<SubtitleRequest, { type: "draw" }>;
type Add = Extract<SubtitleRequest, { type: "add" }>;

interface Renderer {
	add(packet: Add["packet"]): void;
	/** Only pictures are ever asked to. */
	forget?(): void;
	draw(request: Draw): void;
}

async function start(request: Start): Promise<Renderer> {
	if (request.format !== "ass") {
		const track = pictureTrack(request.format, request.header);
		return new PictureRenderer(request.canvas, track, request.format);
	}
	const { assRenderer } = await import("./assRenderer");
	const fonts = await readFonts(request.file).catch(() => []);
	return assRenderer(request.canvas, request.header, fonts);
}

/** The fonts attached to the file. Without them another is used. */
async function readFonts(file: MatroskaFile): Promise<Uint8Array[]> {
	const reader = new RangeReader(
		file.sizeBytes,
		requestRangesOf(file.url),
		() => performance.now(),
	);
	const read = (offset: number, length: number) => reader.read(offset, length);
	const demuxer = new Demuxer(await loadModule(moduleUrl), read);
	demuxer.open(file.sizeBytes, file.durationSecs);
	return demuxer.fonts().map(({ offset, length }) => read(offset, length));
}

class PictureRenderer implements Renderer {
	readonly #canvas: OffscreenCanvas;
	readonly #context: OffscreenCanvasRenderingContext2D;
	readonly #track: PictureTrack;
	readonly #isStretched: boolean;
	#shown: Screen | null = null;

	constructor(
		canvas: OffscreenCanvas,
		track: PictureTrack,
		format: "pgs" | "vobsub",
	) {
		const context = canvas.getContext("2d");
		if (!context) throw new Error("no canvas to draw on");
		this.#canvas = canvas;
		this.#context = context;
		this.#track = track;
		// A DVD's pixels are not square, and are stretched as its film's are.
		this.#isStretched = format === "vobsub";
	}

	add(packet: Add["packet"]): void {
		this.#track.add(packet);
	}

	forget(): void {
		this.#track.forget();
	}

	draw({ time, videoWidth, videoHeight }: Draw): void {
		const screen = this.#at(time);
		if (screen === this.#shown) return;
		this.#shown = screen;
		if (!screen) {
			this.#context.clearRect(0, 0, this.#canvas.width, this.#canvas.height);
			return;
		}
		const stretch =
			this.#isStretched && videoHeight > 0
				? videoWidth / videoHeight / (screen.width / screen.height)
				: 1;
		// Sizing it empties it.
		this.#canvas.width = Math.round(screen.width * stretch);
		this.#canvas.height = screen.height;
		this.#context.setTransform(stretch, 0, 0, 1, 0, 0);
		for (const { x, y, width, height, pixels } of screen.pictures) {
			if (width === 0 || height === 0) continue;
			const picture = new OffscreenCanvas(width, height);
			picture
				.getContext("2d")
				?.putImageData(new ImageData(pixels, width, height), 0, 0);
			this.#context.drawImage(picture, x, y);
		}
	}

	/** A subtitle that is damaged is not shown, and the next one is. */
	#at(time: number): Screen | null {
		try {
			return this.#track.at(time);
		} catch {
			return null;
		}
	}
}

let renderer: Promise<Renderer> | null = null;

scope.onmessage = async ({ data }) => {
	try {
		if (data.type === "start") {
			renderer = start(data);
			await renderer;
			scope.postMessage({ type: "ready" });
			return;
		}
		const ready = await renderer;
		if (data.type === "add") {
			ready?.add(data.packet);
			scope.postMessage({ type: "added", bytes: data.packet.bytes.length });
			return;
		}
		if (data.type === "forget") {
			ready?.forget?.();
			return;
		}
		ready?.draw(data);
		scope.postMessage({ type: "drawn" });
	} catch (error) {
		scope.postMessage({ type: "failed", problem: String(error) });
	}
};
