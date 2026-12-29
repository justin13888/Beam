import {
	afterEach,
	beforeEach,
	describe,
	expect,
	it,
	onTestFinished,
	vi,
} from "vitest";
import { DemuxError, type MatroskaOutput, type MatroskaTrack } from "./demuxer";
import type { SubtitleRequest, SubtitleResponse } from "./drawnSubtitles";
import { MatroskaPlayback, type MatroskaPlaybackEvents } from "./playback";
import { type RemoteDemuxer, remoteDemuxer, type WorkerLike } from "./protocol";

// jsdom has no Media Source Extensions. The fakes below keep only what the
// specification makes this depend on -- which times a buffer holds, that work on
// it finishes later, and that it can be full -- and e2e/matroska.e2e.ts plays
// real files through the real thing.

type Range = [number, number];

let capacitySecs = Number.POSITIVE_INFINITY;
let supported = (_type: string) => true;

class FakeSourceBuffer extends EventTarget {
	ranges: Range[] = [];
	readonly descriptions: string[] = [];
	#isUpdating = false;
	constructor(public type: string) {
		super();
	}
	get buffered() {
		return {
			length: this.ranges.length,
			start: (i: number) => this.ranges[i][0],
			end: (i: number) => this.ranges[i][1],
		};
	}
	appendBuffer(bytes: Uint8Array) {
		const data = JSON.parse(new TextDecoder().decode(bytes));
		if ("init" in data) {
			this.descriptions.push(data.init);
			return this.#update();
		}
		const held = this.ranges.reduce((sum, [from, to]) => sum + to - from, 0);
		if (held + data.end - data.start > capacitySecs) {
			throw new DOMException("full", "QuotaExceededError");
		}
		this.ranges = join([...this.ranges, [data.start, data.end]]);
		this.#update();
	}
	changeType(type: string) {
		this.type = type;
	}
	remove(from: number, to: number) {
		this.ranges = this.ranges.flatMap(([start, end]): Range[] => [
			...(start < from ? [[start, Math.min(end, from)] as Range] : []),
			...(end > to ? [[Math.max(start, to), end] as Range] : []),
		]);
		this.#update();
	}
	#update() {
		if (this.#isUpdating) {
			throw new DOMException("still updating", "InvalidStateError");
		}
		this.#isUpdating = true;
		setTimeout(() => {
			this.#isUpdating = false;
			this.dispatchEvent(new Event("updateend"));
		}, 0);
	}
}

function join(ranges: Range[]): Range[] {
	const joined: Range[] = [];
	for (const [start, end] of ranges.sort(([a], [b]) => a - b)) {
		const last = joined.at(-1);
		if (last && start <= last[1] + 0.001) last[1] = Math.max(last[1], end);
		else joined.push([start, end]);
	}
	return joined;
}

class FakeMediaSource extends EventTarget {
	static latest: FakeMediaSource;
	static isTypeSupported = (type: string) => supported(type);
	duration = Number.NaN;
	hasEnded = false;
	readonly buffers: FakeSourceBuffer[] = [];
	constructor() {
		super();
		FakeMediaSource.latest = this;
	}
	addSourceBuffer(type: string) {
		const buffer = new FakeSourceBuffer(type);
		this.buffers.push(buffer);
		return buffer;
	}
	removeSourceBuffer(buffer: FakeSourceBuffer) {
		this.buffers.splice(this.buffers.indexOf(buffer), 1);
	}
	endOfStream() {
		this.hasEnded = true;
	}
}

const json = (value: unknown) =>
	new TextEncoder().encode(JSON.stringify(value));

const VIDEO: MatroskaTrack = { number: 1, kind: "video", codec: "avc1.64001F" };
const AAC: MatroskaTrack = { number: 2, kind: "audio", codec: "mp4a.40.2" };
const OPUS: MatroskaTrack = { number: 3, kind: "audio", codec: "opus" };
const TEXT: MatroskaTrack = { number: 4, kind: "subtitle", text: "subrip" };

const ASS: MatroskaTrack = { number: 5, kind: "subtitle", text: "ass" };
const PGS: MatroskaTrack = { number: 6, kind: "subtitle", pictures: "pgs" };
const DTS: MatroskaTrack = {
	number: 7,
	kind: "audio",
	problem: "A_DTS audio cannot be repackaged for a browser",
	isDecodable: true,
};
const AC3: MatroskaTrack = {
	number: 8,
	kind: "audio",
	codec: "ac-3",
	isDecodable: true,
};
const isDrawn = ({ text, pictures }: MatroskaTrack) =>
	text === "ass" || !!pictures;

/** A film of one-second segments, with a keyframe every other second. */
class FakeFilm {
	tracks = [VIDEO, AAC, OPUS, TEXT];
	lengthSecs = 600;
	selected: number[] = [];
	softwareCodec: string | null = null;
	readonly seeks: number[] = [];
	/** Failures to give instead of the next answers, one each. */
	failures: DemuxError[] = [];
	/** Where the film stops being readable. */
	damagedAt = Number.POSITIVE_INFINITY;
	firstPicture = 0;
	/** What each picture subtitle is, where that matters. */
	picture: Uint8Array<ArrayBuffer> | null = null;
	/** Tracks whose sound no frame of decodes. */
	undecodable: number[] = [];
	/** What decoding a track's first frames waits for. */
	trial: Promise<void> = Promise.resolve();
	isClosed = false;
	interruptions = 0;
	#at = 0;
	#queue: MatroskaOutput[] = [];

	demuxer = (): RemoteDemuxer => ({
		transfer: null,
		open: async () => {
			this.#mayFail();
			return { duration: this.lengthSecs, tracks: this.tracks };
		},
		select: async (video, audio, codec) => {
			if (codec) await this.trial;
			if (codec && this.undecodable.includes(audio ?? 0)) {
				throw new DemuxError("malformed", "cannot be decoded");
			}
			this.softwareCodec = codec;
			this.selected = [video, ...(audio === null ? [] : [audio])];
		},
		codecPrivate: async (track) => json(`styles of ${track}`),
		initSegment: async (track) => json({ init: `track ${track}` }),
		seek: async (seconds) => {
			this.#mayFail();
			this.seeks.push(seconds);
			this.#at = Math.floor(seconds / 2) * 2;
			this.#queue = [];
			return this.#at;
		},
		next: async () => {
			this.#mayFail();
			if (this.#queue.length === 0) this.#read();
			return this.#queue.shift() ?? { type: "end" };
		},
		interrupt: async () => {
			this.interruptions += 1;
		},
		close: () => {
			this.isClosed = true;
		},
	});

	#mayFail() {
		const failure = this.failures.shift();
		if (failure) throw failure;
	}

	#read() {
		const start = this.#at;
		if (start >= this.damagedAt) throw new DemuxError("malformed", "damaged");
		if (start >= this.lengthSecs) return;
		this.#at += 1;
		const end = this.#at;
		for (const track of this.selected) {
			const isVideo = track === VIDEO.number;
			const from = isVideo ? Math.max(start, this.firstPicture) : start;
			if (from >= end) continue;
			const isKeyframe = isVideo && (start % 2 === 0 || from > start);
			this.#queue.push({
				type: "segment",
				track,
				keyframes: isKeyframe ? [from] : [],
				bytes: json({ start: from, end }),
			});
		}
		this.#queue.push({
			type: "caption",
			track: TEXT.number,
			start,
			end,
			isDeflated: false,
			bytes: new TextEncoder().encode(`line ${start}`),
		});
		for (const { number, pictures } of this.tracks.filter(isDrawn)) {
			this.#queue.push({
				type: "caption",
				track: number,
				start,
				end: null,
				isDeflated: false,
				bytes: (pictures && this.picture) || json({ track: number, start }),
			});
		}
	}
}

/** The part of a media element this follows, played by hand. */
class FakeMedia extends EventTarget {
	#time = 0;
	error: MediaError | null = null;
	seeking = false;
	paused = false;
	readyState = 4;
	videoWidth = 640;
	videoHeight = 360;
	get currentTime() {
		return this.#time;
	}
	set currentTime(time: number) {
		this.#time = time;
		this.dispatchEvent(new Event("seeking"));
	}
	playTo(time: number) {
		this.#time = time;
		this.dispatchEvent(new Event("timeupdate"));
	}
}

/** The worker that draws, answered by hand. */
class FakeSubtitleWorker implements WorkerLike {
	onmessage: Worker["onmessage"] = null;
	onerror: Worker["onerror"] = null;
	readonly requests: SubtitleRequest[] = [];
	isStopped = false;
	postMessage(request: SubtitleRequest) {
		this.requests.push(request);
	}
	terminate() {
		this.isStopped = true;
	}
	answer(data: SubtitleResponse) {
		this.onmessage?.call(
			this as unknown as Worker,
			new MessageEvent("message", { data }),
		);
	}
	of<Type extends SubtitleRequest["type"]>(type: Type) {
		return this.requests.filter(
			(it): it is Extract<SubtitleRequest, { type: Type }> => it.type === type,
		);
	}
}

let subtitles: FakeSubtitleWorker | null = null;
let sizeBytes = 1000;
let film: FakeFilm;
let media: FakeMedia;
let playback: MatroskaPlayback;
const events = {
	onRefusedTracks: vi.fn<MatroskaPlaybackEvents["onRefusedTracks"]>(),
	onCaption: vi.fn<MatroskaPlaybackEvents["onCaption"]>(),
	onAudioTrack: vi.fn<MatroskaPlaybackEvents["onAudioTrack"]>(),
	onDrawnSubtitle: vi.fn<MatroskaPlaybackEvents["onDrawnSubtitle"]>(),
	onReadFailed: vi.fn<MatroskaPlaybackEvents["onReadFailed"]>(),
	onReadsGoOn: vi.fn(),
	onError: vi.fn<MatroskaPlaybackEvents["onError"]>(),
};

/** Let everything under way come to rest, timed waits left alone. */
const settle = () => vi.advanceTimersByTimeAsync(400);

async function open(audioIndex: number | null = 0, isMetered = false) {
	playback = new MatroskaPlayback(
		{ url: "http://localhost:8000/f", sizeBytes, durationSecs: 600 },
		audioIndex,
		() => media as unknown as HTMLVideoElement,
		events,
		isMetered,
		film.demuxer,
		() => {
			subtitles = new FakeSubtitleWorker();
			return subtitles;
		},
	);
	FakeMediaSource.latest.dispatchEvent(new Event("sourceopen"));
	await settle();
}

const buffers = () => FakeMediaSource.latest.buffers;
const ranges = () => buffers().map((buffer) => buffer.ranges);

beforeEach(() => {
	vi.useFakeTimers();
	vi.stubGlobal("MediaSource", FakeMediaSource);
	vi.stubGlobal(
		"URL",
		Object.assign(class extends URL {}, {
			createObjectURL: () => "blob:film",
			revokeObjectURL: vi.fn(),
		}),
	);
	capacitySecs = Number.POSITIVE_INFINITY;
	supported = () => true;
	film = new FakeFilm();
	media = new FakeMedia();
});

afterEach(() => {
	playback.destroy();
	vi.unstubAllGlobals();
	vi.useRealTimers();
	vi.clearAllMocks();
});

describe("MatroskaPlayback", () => {
	it("reads a minute ahead, and on as the viewer watches", async () => {
		await open();
		expect(FakeMediaSource.latest.duration).toBe(600);
		expect(buffers().map(({ type }) => type)).toEqual([
			'video/mp4; codecs="avc1.64001F"',
			'audio/mp4; codecs="mp4a.40.2"',
		]);
		expect(ranges()).toEqual([[[0, 60]], [[0, 60]]]);

		media.playTo(10);
		await settle();
		expect(ranges()).toEqual([[[0, 70]], [[0, 70]]]);
	});

	it("holds a bounded stretch of a long film, cut at a keyframe", async () => {
		await open();
		for (let time = 5; time <= 301; time += 4) {
			media.playTo(time);
			await settle();
		}
		const [[video]] = ranges();
		// The keyframe at or before half a minute behind.
		expect(video).toEqual([270, 361]);
	});

	it("starts again from the keyframe before a seek outside what it holds", async () => {
		await open();
		media.currentTime = 401;
		await settle();
		expect(ranges()).toEqual([[[400, 461]], [[400, 461]]]);

		media.currentTime = 7;
		await settle();
		expect(ranges()).toEqual([[[6, 67]], [[6, 67]]]);
	});

	it("leaves the buffer alone for a seek inside it", async () => {
		await open();
		media.currentTime = 20;
		await settle();
		expect(film.seeks).toEqual([0]);
		expect(ranges()[0]).toEqual([[0, 80]]);
	});

	it("goes to the last of several seeks", async () => {
		await open();
		for (const time of [100, 200, 300]) media.currentTime = time;
		await settle();
		expect(ranges()[0]).toEqual([[300, 360]]);
		expect(film.seeks.at(-1)).toBe(300);
	});

	it("changes to another audio track where the viewer is", async () => {
		await open();
		media.playTo(12);
		await settle();
		playback.selectAudio(1);
		await settle();

		const [, audio] = buffers();
		expect(film.selected).toEqual([VIDEO.number, OPUS.number]);
		expect(audio.type).toBe('audio/mp4; codecs="opus"');
		expect(audio.descriptions).toEqual(["track 2", "track 3"]);
		expect(ranges()).toEqual([[[12, 72]], [[12, 72]]]);
		expect(media.currentTime).toBe(12);
	});

	it("plays a track the browser takes in place of one it refuses, and says so", async () => {
		supported = (type) => !type.includes("mp4a");
		await open(0);
		expect(film.selected).toEqual([VIDEO.number, OPUS.number]);
		expect(events.onAudioTrack).toHaveBeenLastCalledWith(1);

		playback.selectAudio(0);
		await settle();
		expect(film.selected).toEqual([VIDEO.number, OPUS.number]);
		expect(events.onAudioTrack).toHaveBeenLastCalledWith(1);
	});

	it("says which tracks the demuxer refuses, by their place among their kind", async () => {
		const problem = "its frames are stored compressed";
		film.tracks = [
			VIDEO,
			{ number: 5, kind: "audio", problem },
			AAC,
			TEXT,
			{ number: 6, kind: "subtitle", problem },
		];
		await open(0);
		expect(events.onRefusedTracks.mock.calls).toEqual([
			[{ audio: new Map([[0, problem]]), subtitles: new Map([[1, problem]]) }],
		]);
		expect(events.onAudioTrack).toHaveBeenLastCalledWith(1);
	});

	it("fails once a demuxer whose script never loads has been tried enough", async () => {
		let launched = 0;
		const deadWorker = () => {
			launched += 1;
			const worker = {
				onmessage: null,
				onerror: null as ((event: ErrorEvent) => void) | null,
				postMessage: () => {},
				terminate: () => {},
			};
			// A browser says so once for each worker, and never answers.
			setTimeout(() => worker.onerror?.(new ErrorEvent("error")), 0);
			return worker;
		};
		film.demuxer = () => remoteDemuxer(deadWorker);
		await open();
		expect(events.onError).not.toHaveBeenCalled();
		await vi.advanceTimersByTimeAsync(70_000);
		// At 1, 3, 7 and 15 seconds, and every eight after, for a minute.
		expect(launched).toBe(11);
		expect(events.onError.mock.calls).toEqual([[2]]);
	});

	it("refuses a film whose picture the browser cannot decode", async () => {
		supported = (type) => !type.startsWith("video");
		await open();
		expect(events.onError.mock.calls).toEqual([[4]]);
	});

	it("hands over each subtitle with the track it belongs to", async () => {
		await open();
		expect(events.onCaption.mock.calls[3]).toEqual([
			{ subtitleIndex: 0, start: 3, end: 4, text: "line 3" },
		]);
	});

	it("ends the stream with the film, and takes it up again after a seek", async () => {
		film.lengthSecs = 20;
		await open();
		expect(FakeMediaSource.latest.hasEnded).toBe(true);
		expect(ranges()[0]).toEqual([[0, 20]]);

		film.lengthSecs = 600;
		media.currentTime = 100;
		await settle();
		expect(ranges()[0]).toEqual([[100, 160]]);
	});

	it("goes to the first picture of a film that starts without one", async () => {
		film.firstPicture = 3.5;
		await open();
		expect(media.currentTime).toBe(3.5);
		expect(ranges()[0]).toEqual([[3.5, 64]]);
	});

	it("makes do with a buffer the browser calls full", async () => {
		capacitySecs = 12;
		await open();
		expect(ranges()[0]).toEqual([[0, 12]]);

		for (let time = 1; time <= 100; time += 1) {
			media.playTo(time);
			await settle();
		}
		const [[[start, end]]] = ranges();
		expect(start).toBeLessThanOrEqual(100);
		expect(end).toBeGreaterThan(101);
		expect(events.onError).not.toHaveBeenCalled();
	});

	it("reads on where it was once a lost connection is back", async () => {
		await open();
		const lost = new DemuxError("source", "gone");
		film.failures = [lost, lost, lost];
		media.playTo(10);
		await vi.advanceTimersByTimeAsync(10_000);

		expect(ranges()).toEqual([[[0, 70]], [[0, 70]]]);
		expect(film.seeks.at(-1)).toBe(60);
		expect(events.onError).not.toHaveBeenCalled();
	});

	it("gives up on a connection that stays lost, once nothing is left to play", async () => {
		await open();
		film.failures = Array(50).fill(new DemuxError("source", "gone"));
		media.playTo(10);
		await vi.advanceTimersByTimeAsync(120_000);
		expect(events.onReadFailed).toHaveBeenLastCalledWith(false);
		expect(events.onError).not.toHaveBeenCalled();

		media.playTo(59.8);
		await vi.advanceTimersByTimeAsync(60_000);
		expect(events.onReadFailed).toHaveBeenLastCalledWith(true);
		expect(events.onError).not.toHaveBeenCalled();
		await vi.advanceTimersByTimeAsync(20_000);
		expect(events.onError.mock.calls).toEqual([[2]]);
	});

	it("tries at once when told that the network is back", async () => {
		await open();
		expect(playback.readAgain()).toBe(false);
		const lost = new DemuxError("source", "gone");
		film.failures = Array(4).fill(lost);
		media.playTo(10);
		await vi.advanceTimersByTimeAsync(8_000);
		expect(film.failures).toEqual([]);
		expect(ranges()[0]).toEqual([[0, 60]]);

		expect(events.onReadsGoOn).not.toHaveBeenCalled();
		expect(playback.readAgain()).toBe(true);
		await settle();
		expect(ranges()[0]).toEqual([[0, 70]]);
		expect(events.onReadsGoOn).toHaveBeenCalledTimes(1);
	});

	it("holds less of a film on a metered connection, and of one too big to hold", async () => {
		await open(0, true);
		expect(ranges()[0]).toEqual([[0, 20]]);
		playback.destroy();

		// 80 Mbit/s: a minute of it is six times what a browser lets a page hold.
		sizeBytes = 6_000_000_000;
		onTestFinished(() => {
			sizeBytes = 1000;
		});
		await open();
		expect(ranges()[0]).toEqual([[0, 7]]);
	});

	it("does not ask again for a file the server refuses", async () => {
		film.failures = Array(3).fill(new DemuxError("source", "gone", 404));
		await open();
		expect(events.onError.mock.calls).toEqual([[2]]);
		expect(film.failures).toHaveLength(2);
	});

	it("plays up to the damage, then fails, and recovers when sent elsewhere", async () => {
		film.damagedAt = 15;
		await open();
		expect(ranges()[0]).toEqual([[0, 15]]);
		expect(events.onError).not.toHaveBeenCalled();
		media.playTo(14.8);
		expect(events.onError.mock.calls).toEqual([[3]]);

		film.damagedAt = Number.POSITIVE_INFINITY;
		media.currentTime = 100;
		await settle();
		expect(ranges()[0]).toEqual([[100, 160]]);
	});

	it("starts over where playback stands on nothing", async () => {
		await open();
		// A browser may let go of what it holds; no seek says so.
		for (const buffer of buffers()) buffer.ranges = [[20, 30]];
		media.readyState = 2;
		media.playTo(5);
		await settle();
		expect(ranges()[0]).toEqual([[4, 65]]);
	});

	it("has DTS decoded where that is all there is, and says no more of it", async () => {
		film.tracks = [VIDEO, DTS];
		await open(null);
		expect(film.selected).toEqual([VIDEO.number, DTS.number]);
		expect(film.softwareCodec).toBe("dts");
		expect(buffers()[1].type).toBe('audio/mp4; codecs="flac"');
		expect(events.onAudioTrack).toHaveBeenLastCalledWith(0);
		expect(events.onRefusedTracks.mock.lastCall?.[0].audio.size).toBe(0);
	});

	it("goes from a track the browser decodes to one it does not, and back", async () => {
		supported = (type) => !type.includes("ac-3");
		film.tracks = [VIDEO, AC3, AAC];
		await open(null);
		expect(film.softwareCodec).toBeNull();
		expect(film.selected).toEqual([VIDEO.number, AAC.number]);

		playback.selectAudio(0);
		await settle();
		expect(film.softwareCodec).toBe("ac3");
		expect(buffers()[1].type).toBe('audio/mp4; codecs="flac"');
		playback.selectAudio(1);
		await settle();
		expect(film.softwareCodec).toBeNull();
		expect(buffers()[1].type).toBe('audio/mp4; codecs="mp4a.40.2"');
	});

	it("plays on without sound that does not decode after all, and says so", async () => {
		film.tracks = [VIDEO, DTS];
		film.undecodable = [DTS.number];
		await open(null);
		expect(film.selected).toEqual([VIDEO.number]);
		expect(ranges()).toEqual([[[0, 60]]]);
		expect(events.onAudioTrack).toHaveBeenLastCalledWith(null);
		expect(events.onRefusedTracks.mock.lastCall?.[0].audio).toEqual(
			new Map([[0, "it could not be decoded"]]),
		);
		expect(events.onError).not.toHaveBeenCalled();
	});

	it("goes to another track where the one picked does not decode", async () => {
		film.tracks = [VIDEO, DTS, AAC];
		film.undecodable = [DTS.number];
		await open(0);
		expect(film.selected).toEqual([VIDEO.number, AAC.number]);
		expect(buffers()[1].type).toBe('audio/mp4; codecs="mp4a.40.2"');
		expect(buffers()[1].descriptions).toEqual(["track 2"]);
		expect(ranges()).toEqual([[[0, 60]], [[0, 60]]]);
		expect(events.onAudioTrack).toHaveBeenLastCalledWith(1);
		playback.selectAudio(0);
		await settle();
		expect(film.selected).toEqual([VIDEO.number, AAC.number]);
		expect(events.onError).not.toHaveBeenCalled();
	});

	it.each([
		{ to: "one the browser decodes", picked: AAC, codec: null },
		{ to: "another it does not", picked: AC3, codec: "ac3" },
	])(
		"blames only the track tried when the viewer left it for $to",
		async ({ picked, codec }) => {
			supported = (type) => !type.includes("ac-3");
			film.tracks = [VIDEO, DTS, picked];
			film.undecodable = [DTS.number];
			let finishTrial = () => {};
			film.trial = new Promise((resolve) => {
				finishTrial = resolve;
			});
			await open(0);
			expect(film.selected).toEqual([]);

			playback.selectAudio(1);
			finishTrial();
			await settle();
			expect(film.selected).toEqual([VIDEO.number, picked.number]);
			expect(film.softwareCodec).toBe(codec);
			expect(buffers()[1].descriptions).toEqual([`track ${picked.number}`]);
			expect(ranges()).toEqual([[[0, 60]], [[0, 60]]]);
			expect(events.onRefusedTracks.mock.lastCall?.[0].audio).toEqual(
				new Map([[0, "it could not be decoded"]]),
			);
			expect(events.onError).not.toHaveBeenCalled();
		},
	);

	it("leaves DTS be in a browser that takes no FLAC either", async () => {
		supported = (type) => !type.includes("flac");
		film.tracks = [VIDEO, DTS, AAC];
		await open(0);
		expect(film.selected).toEqual([VIDEO.number, AAC.number]);
		expect(events.onRefusedTracks.mock.lastCall?.[0].audio).toEqual(
			new Map([[0, DTS.problem]]),
		);
	});

	describe("drawing subtitles", () => {
		let host: HTMLElement;

		beforeEach(async () => {
			subtitles = null;
			vi.stubGlobal("OffscreenCanvas", class {});
			for (const [side, size] of [
				["clientWidth", 1280],
				["clientHeight", 800],
			] as const) {
				vi.spyOn(HTMLCanvasElement.prototype, side, "get").mockReturnValue(
					size,
				);
			}
			Object.assign(HTMLCanvasElement.prototype, {
				transferControlToOffscreen: () => "offscreen",
			});
			host = document.createElement("div");
			film.tracks = [VIDEO, AAC, TEXT, ASS, PGS];
			await open();
		});

		afterEach(() => {
			vi.restoreAllMocks();
			Reflect.deleteProperty(
				HTMLCanvasElement.prototype,
				"transferControlToOffscreen",
			);
		});

		async function draw(index: number | null) {
			playback.drawSubtitle(index, host);
			await settle();
			return subtitles as FakeSubtitleWorker;
		}

		it("starts nothing until such a track is chosen", async () => {
			expect(await draw(0)).toBeNull();
			expect(host.childElementCount).toBe(0);
		});

		it("gives the worker the track, what was read of it, and what is read next", async () => {
			const worker = await draw(1);
			expect(worker.requests[0]).toMatchObject({
				type: "start",
				format: "ass",
				header: json("styles of 5"),
				file: { url: "http://localhost:8000/f" },
			});
			const starts = () => worker.of("add").map(({ packet }) => packet.start);
			// The last second's come with the next one's.
			expect(starts()).toEqual(Array.from({ length: 59 }, (_, i) => i));
			media.playTo(2);
			await settle();
			expect(starts()).toEqual(Array.from({ length: 61 }, (_, i) => i));
			expect(events.onDrawnSubtitle).not.toHaveBeenCalled();
			worker.answer({ type: "ready" });
			expect(events.onDrawnSubtitle).toHaveBeenLastCalledWith(1);
			// Going back reads the same ones again, which it has.
			media.currentTime = 200;
			await settle();
			media.currentTime = 0;
			await settle();
			expect(new Set(starts()).size).toBe(starts().length);
		});

		it("forgets the pictures from before a seek past what was read", async () => {
			const worker = await draw(2);
			worker.answer({ type: "ready" });
			worker.answer({ type: "drawn" });
			// Within what was read there is nothing to forget.
			media.currentTime = 20;
			await settle();
			expect(worker.of("forget")).toEqual([]);
			worker.answer({ type: "drawn" });

			const before = worker.requests.length;
			media.currentTime = 400;
			await settle();
			const [first, second, ...rest] = worker.requests.slice(before);
			expect(first).toEqual({ type: "forget" });
			// At once, not when the next picture comes.
			expect(second).toMatchObject({ type: "draw", time: 400 });
			expect(rest[0]).toMatchObject({ type: "add", packet: { start: 400 } });

			// Nor does a worker started later get them, or go without them when
			// the viewer comes back.
			await draw(null);
			const later = await draw(2);
			const starts = () => later.of("add").map(({ packet }) => packet.start);
			expect(Math.min(...starts())).toBe(400);
			media.currentTime = 0;
			await settle();
			expect(Math.min(...starts())).toBe(0);
		});

		it("keeps the pictures when only the audio track changes", async () => {
			film.tracks = [VIDEO, AAC, OPUS, TEXT, ASS, PGS];
			playback.destroy();
			await open();
			const worker = await draw(2);
			playback.selectAudio(1);
			await settle();
			expect(film.selected).toEqual([VIDEO.number, OPUS.number]);
			expect(worker.of("forget")).toEqual([]);
		});

		it("gives up on pictures that pile up before the worker takes them", async () => {
			film.picture = new Uint8Array(16 * 1024 * 1024);
			const worker = await draw(2);
			media.playTo(4);
			await settle();
			expect(worker.isStopped).toBe(false);
			for (const { packet } of worker.of("add")) {
				worker.answer({ type: "added", bytes: packet.bytes.length });
			}
			media.playTo(10);
			await settle();
			expect(worker.isStopped).toBe(false);
			media.playTo(18);
			await settle();
			expect(worker.isStopped).toBe(true);
			expect(events.onRefusedTracks.mock.lastCall?.[0].subtitles.size).toBe(1);
			expect(events.onError).not.toHaveBeenCalled();
		});

		it("asks for one frame at a time, the latest, as large as the film is shown", async () => {
			const worker = await draw(2);
			media.playTo(1);
			expect(worker.of("draw")).toEqual([]);
			worker.answer({ type: "ready" });
			for (const time of [2, 3, 4]) media.playTo(time);
			worker.answer({ type: "drawn" });
			worker.answer({ type: "drawn" });
			const drawn = worker.of("draw");
			expect(drawn.map(({ time }) => time)).toEqual([1, 4]);
			expect(drawn[0]).toMatchObject({ width: 1280, height: 720 });
		});

		it("goes from one track to another, and to none", async () => {
			const first = await draw(1);
			first.answer({ type: "ready" });
			const second = await draw(2);
			expect(first.isStopped).toBe(true);
			expect(events.onDrawnSubtitle).toHaveBeenLastCalledWith(null);
			expect(second.requests[0]).toMatchObject({ format: "pgs" });
			expect(host.childElementCount).toBe(1);
			await draw(null);
			expect(second.isStopped).toBe(true);
			expect(host.childElementCount).toBe(0);
		});

		it("falls back to the text of a styled track that fails, and plays on", async () => {
			const worker = await draw(1);
			worker.answer({ type: "ready" });
			worker.answer({ type: "failed", problem: "memory" });
			expect(worker.isStopped).toBe(true);
			expect(host.childElementCount).toBe(0);
			expect(events.onDrawnSubtitle).toHaveBeenLastCalledWith(null);
			expect(events.onRefusedTracks.mock.lastCall?.[0].subtitles.size).toBe(0);
			expect(events.onError).not.toHaveBeenCalled();
			media.playTo(20);
			await settle();
			expect(ranges()[0]).toEqual([[0, 80]]);
			// It is not tried again.
			await draw(null);
			expect(await draw(1)).toBe(worker);
		});

		it("gives up on a picture track whose worker is stuck, and says so", async () => {
			const worker = await draw(2);
			worker.answer({ type: "ready" });
			await vi.advanceTimersByTimeAsync(9_000);
			expect(worker.isStopped).toBe(false);
			await vi.advanceTimersByTimeAsync(2_000);
			expect(worker.isStopped).toBe(true);
			expect(events.onRefusedTracks.mock.lastCall?.[0].subtitles).toEqual(
				new Map([[2, "it could not be drawn"]]),
			);
		});
	});

	it("stops the demuxer and lets the film go when it is done with", async () => {
		await open();
		playback.destroy();
		expect(film.isClosed).toBe(true);
		expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:film");
		media.playTo(59);
		await settle();
		expect(ranges()[0]).toEqual([[0, 60]]);
	});
});
