/**
 * The subtitles that are drawn rather than written: styled ones, and pictures.
 * A canvas over the film, and the worker that draws on it.
 *
 * The film never waits for any of it. Frames are asked for as they are shown and
 * one at a time, so a slow worker skips some; one that says it failed, or says
 * nothing for too long, is stopped, and the player goes on without.
 */
import type { PictureFormat } from "./demuxer";
import type { SubtitlePacket } from "./pictures";
import type { MatroskaFile, WorkerLike } from "./protocol";

export type DrawnFormat = "ass" | PictureFormat;

/** What the page asks of the worker. */
export type SubtitleRequest =
	| {
			type: "start";
			canvas: OffscreenCanvas;
			format: DrawnFormat;
			/** The track's styles or palette. */
			header: Uint8Array;
			file: MatroskaFile;
	  }
	| { type: "add"; packet: SubtitlePacket }
	/** The viewer went where the packets so far do not reach. For pictures. */
	| { type: "forget" }
	| {
			type: "draw";
			time: number;
			/** How large the film is on the screen, in its pixels. */
			width: number;
			height: number;
			videoWidth: number;
			videoHeight: number;
	  };

/** What it answers: `drawn` to each `draw`, and `added` to each `add`. */
export type SubtitleResponse =
	| { type: "ready" }
	| { type: "added"; bytes: number }
	| { type: "drawn" }
	| { type: "failed"; problem: string };

export interface DrawnSubtitlesEvents {
	/** The canvas shows this track from now on. */
	onReady(): void;
	/** It does not, or no longer. Nothing more is told. */
	onFailed(): void;
}

/** How long one frame may take. Past this it is not slow but stuck. */
const STUCK_MS = 10_000;
/** The most to have on its way to the worker, which holds a packet to its own
 * limit only once it gets to it. Twice what a `PacketStore` hands over. */
const MOST_UNREAD_BYTES = 128 * 1024 * 1024;
/** The most pixels worth drawing: those of an ultra high definition film. */
const MOST_PIXELS = 3840 * 2160;

/** Whether this browser can draw them at all. */
export function canDrawSubtitles(): boolean {
	return (
		"OffscreenCanvas" in globalThis &&
		"transferControlToOffscreen" in HTMLCanvasElement.prototype
	);
}

export function startSubtitleWorker(): WorkerLike {
	return new Worker(new URL("./subtitleWorker.ts", import.meta.url), {
		type: "module",
	});
}

export class DrawnSubtitles {
	readonly #media: HTMLVideoElement;
	readonly #canvas = document.createElement("canvas");
	readonly #worker: WorkerLike;
	readonly #events: DrawnSubtitlesEvents;
	readonly #listeners = new AbortController();
	#isReady = false;
	#unreadBytes = 0;
	/** The time of the frame to draw once the worker is done with the last. */
	#wanted: number | null = null;
	#stuck: ReturnType<typeof setTimeout> | null = null;
	#frame: number | null = null;

	constructor(
		host: HTMLElement,
		media: HTMLVideoElement,
		track: { format: DrawnFormat; header: Uint8Array; file: MatroskaFile },
		events: DrawnSubtitlesEvents,
		start: () => WorkerLike,
	) {
		this.#media = media;
		this.#events = events;
		// As the film itself is fitted into the player.
		Object.assign(this.#canvas.style, {
			position: "absolute",
			inset: "0",
			width: "100%",
			height: "100%",
			objectFit: "contain",
		});
		host.append(this.#canvas);
		this.#worker = start();
		this.#worker.onmessage = ({ data }: MessageEvent<SubtitleResponse>) =>
			this.#answered(data);
		this.#worker.onerror = () => this.#failed();
		const canvas = this.#canvas.transferControlToOffscreen();
		this.#send({ type: "start", canvas, ...track }, [canvas]);

		const { signal } = this.#listeners;
		for (const event of ["seeked", "timeupdate", "resize"]) {
			media.addEventListener(event, () => this.#want(media.currentTime), {
				signal,
			});
		}
		this.#follow();
	}

	add(packet: SubtitlePacket): void {
		this.#unreadBytes += packet.bytes.length;
		if (this.#unreadBytes > MOST_UNREAD_BYTES) {
			this.#failed();
			return;
		}
		this.#send({ type: "add", packet });
		// One that came late, for a film standing still.
		if (this.#media.paused) this.#want(this.#media.currentTime);
	}

	/** Show none of the pictures given so far. */
	forget(): void {
		this.#send({ type: "forget" });
		this.#want(this.#media.currentTime);
	}

	destroy(): void {
		this.#listeners.abort();
		if (this.#stuck !== null) clearTimeout(this.#stuck);
		if (this.#frame !== null) {
			this.#media.cancelVideoFrameCallback(this.#frame);
		}
		this.#worker.onmessage = null;
		this.#worker.onerror = null;
		this.#worker.terminate();
		this.#canvas.remove();
	}

	#send(request: SubtitleRequest, transfer: Transferable[] = []): void {
		this.#worker.postMessage(request, transfer);
	}

	/** Ask for each frame of the film as it is shown, where the browser says.
	 * Elsewhere `timeupdate`, a few times a second, has to do. */
	#follow(): void {
		if (!("requestVideoFrameCallback" in this.#media)) return;
		this.#frame = this.#media.requestVideoFrameCallback((_, { mediaTime }) => {
			this.#want(mediaTime);
			this.#follow();
		});
	}

	#want(time: number): void {
		this.#wanted = time;
		this.#draw();
	}

	#draw(): void {
		if (!this.#isReady || this.#stuck !== null || this.#wanted === null) return;
		const { videoWidth, videoHeight } = this.#media;
		const { clientWidth, clientHeight } = this.#canvas;
		if (!videoWidth || !videoHeight || !clientWidth || !clientHeight) return;
		const time = this.#wanted;
		this.#wanted = null;
		const fitted = Math.min(
			clientWidth / videoWidth,
			clientHeight / videoHeight,
		);
		const scale = Math.min(
			fitted * (globalThis.devicePixelRatio || 1),
			Math.sqrt(MOST_PIXELS / (videoWidth * videoHeight)),
		);
		this.#stuck = setTimeout(() => this.#failed(), STUCK_MS);
		this.#send({
			type: "draw",
			time,
			width: Math.max(Math.round(videoWidth * scale), 1),
			height: Math.max(Math.round(videoHeight * scale), 1),
			videoWidth,
			videoHeight,
		});
	}

	#answered(response: SubtitleResponse): void {
		switch (response.type) {
			case "ready":
				this.#isReady = true;
				this.#events.onReady();
				this.#want(this.#media.currentTime);
				return;
			case "added":
				this.#unreadBytes -= response.bytes;
				return;
			case "drawn":
				if (this.#stuck !== null) clearTimeout(this.#stuck);
				this.#stuck = null;
				this.#draw();
				return;
			case "failed":
				this.#failed();
		}
	}

	#failed(): void {
		this.destroy();
		this.#events.onFailed();
	}
}

/** What was read of the subtitles that are drawn, kept so that a track chosen
 * later has the ones already read. A film's pictures come to more than is worth
 * holding, so the oldest are let go: they are read again if the viewer goes
 * back. */
export class PacketStore {
	readonly #limit: number;
	readonly #packets = new Map<
		string,
		{ subtitleIndex: number; packet: SubtitlePacket }
	>();
	#bytes = 0;

	constructor(limit = 64 * 1024 * 1024) {
		this.#limit = limit;
	}

	/** Whether it was not here already. */
	add(subtitleIndex: number, packet: SubtitlePacket): boolean {
		// Several styled lines may start and end together, and differ only in
		// their text, which a number at its start tells apart.
		const head = packet.bytes.subarray(0, 12).join();
		const key = [subtitleIndex, packet.start, packet.bytes.length, head].join(
			"/",
		);
		if (this.#packets.has(key)) return false;
		this.#packets.set(key, { subtitleIndex, packet });
		this.#bytes += packet.bytes.length;
		for (const [oldest, { packet }] of this.#packets) {
			if (this.#bytes <= this.#limit) break;
			this.#packets.delete(oldest);
			this.#bytes -= packet.bytes.length;
		}
		return true;
	}

	/** Let go of a track's. */
	forget(subtitleIndex: number): void {
		for (const [key, held] of this.#packets) {
			if (held.subtitleIndex !== subtitleIndex) continue;
			this.#packets.delete(key);
			this.#bytes -= held.packet.bytes.length;
		}
	}

	of(subtitleIndex: number): SubtitlePacket[] {
		return [...this.#packets.values()]
			.filter((held) => held.subtitleIndex === subtitleIndex)
			.map(({ packet }) => packet);
	}
}
