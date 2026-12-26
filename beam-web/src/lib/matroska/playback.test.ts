import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DemuxError, type MatroskaOutput, type MatroskaTrack } from "./demuxer";
import { MatroskaPlayback, type MatroskaPlaybackEvents } from "./playback";
import { type RemoteDemuxer, remoteDemuxer } from "./protocol";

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

/** A film of one-second segments, with a keyframe every other second. */
class FakeFilm {
	tracks = [VIDEO, AAC, OPUS, TEXT];
	lengthSecs = 600;
	selected: number[] = [];
	readonly seeks: number[] = [];
	/** Failures to give instead of the next answers, one each. */
	failures: DemuxError[] = [];
	/** Where the film stops being readable. */
	damagedAt = Number.POSITIVE_INFINITY;
	firstPicture = 0;
	isClosed = false;
	#at = 0;
	#queue: MatroskaOutput[] = [];

	demuxer = (): RemoteDemuxer => ({
		open: async () => {
			this.#mayFail();
			return { duration: this.lengthSecs, tracks: this.tracks };
		},
		select: async (video, audio) => {
			this.selected = [video, ...(audio === null ? [] : [audio])];
		},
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
			bytes: new TextEncoder().encode(`line ${start}`),
		});
	}
}

/** The part of a media element this follows, played by hand. */
class FakeMedia extends EventTarget {
	#time = 0;
	error: MediaError | null = null;
	seeking = false;
	paused = false;
	readyState = 4;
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

let film: FakeFilm;
let media: FakeMedia;
let playback: MatroskaPlayback;
const events = {
	onRefusedTracks: vi.fn<MatroskaPlaybackEvents["onRefusedTracks"]>(),
	onCaption: vi.fn<MatroskaPlaybackEvents["onCaption"]>(),
	onAudioTrack: vi.fn<MatroskaPlaybackEvents["onAudioTrack"]>(),
	onError: vi.fn<MatroskaPlaybackEvents["onError"]>(),
};

/** Let everything under way come to rest, timed waits left alone. */
const settle = () => vi.advanceTimersByTimeAsync(400);

async function open(audioIndex: number | null = 0) {
	playback = new MatroskaPlayback(
		{ url: "http://localhost:8000/f", sizeBytes: 1000, durationSecs: null },
		audioIndex,
		() => media as unknown as HTMLMediaElement,
		events,
		film.demuxer,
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
	it("reads half a minute ahead, and on as the viewer watches", async () => {
		await open();
		expect(FakeMediaSource.latest.duration).toBe(600);
		expect(buffers().map(({ type }) => type)).toEqual([
			'video/mp4; codecs="avc1.64001F"',
			'audio/mp4; codecs="mp4a.40.2"',
		]);
		expect(ranges()).toEqual([[[0, 30]], [[0, 30]]]);

		media.playTo(10);
		await settle();
		expect(ranges()).toEqual([[[0, 40]], [[0, 40]]]);
	});

	it("holds a bounded stretch of a long film, cut at a keyframe", async () => {
		await open();
		for (let time = 5; time <= 301; time += 4) {
			media.playTo(time);
			await settle();
		}
		const [[video]] = ranges();
		// The keyframe at or before half a minute behind.
		expect(video).toEqual([270, 331]);
	});

	it("starts again from the keyframe before a seek outside what it holds", async () => {
		await open();
		media.currentTime = 401;
		await settle();
		expect(ranges()).toEqual([[[400, 431]], [[400, 431]]]);

		media.currentTime = 7;
		await settle();
		expect(ranges()).toEqual([[[6, 37]], [[6, 37]]]);
	});

	it("leaves the buffer alone for a seek inside it", async () => {
		await open();
		media.currentTime = 20;
		await settle();
		expect(film.seeks).toEqual([0]);
		expect(ranges()[0]).toEqual([[0, 50]]);
	});

	it("goes to the last of several seeks", async () => {
		await open();
		for (const time of [100, 200, 300]) media.currentTime = time;
		await settle();
		expect(ranges()[0]).toEqual([[300, 330]]);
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
		expect(ranges()).toEqual([[[12, 42]], [[12, 42]]]);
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
		await vi.advanceTimersByTimeAsync(60_000);
		expect(launched).toBe(6);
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
		expect(ranges()[0]).toEqual([[100, 130]]);
	});

	it("goes to the first picture of a film that starts without one", async () => {
		film.firstPicture = 3.5;
		await open();
		expect(media.currentTime).toBe(3.5);
		expect(ranges()[0]).toEqual([[3.5, 34]]);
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

		expect(ranges()).toEqual([[[0, 40]], [[0, 40]]]);
		expect(film.seeks.at(-1)).toBe(30);
		expect(events.onError).not.toHaveBeenCalled();
	});

	it("gives up on a connection that stays lost, once nothing is left to play", async () => {
		await open();
		film.failures = Array(50).fill(new DemuxError("source", "gone"));
		media.playTo(10);
		await vi.advanceTimersByTimeAsync(60_000);
		expect(film.failures).toHaveLength(50 - 6);
		expect(events.onError).not.toHaveBeenCalled();

		media.playTo(29.8);
		await settle();
		media.playTo(29.9);
		expect(events.onError.mock.calls).toEqual([[2]]);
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
		expect(ranges()[0]).toEqual([[100, 130]]);
	});

	it("starts over where playback stands on nothing", async () => {
		await open();
		// A browser may let go of what it holds; no seek says so.
		for (const buffer of buffers()) buffer.ranges = [[20, 30]];
		media.readyState = 2;
		media.playTo(5);
		await settle();
		expect(ranges()[0]).toEqual([[4, 35]]);
	});

	it("stops the demuxer and lets the film go when it is done with", async () => {
		await open();
		playback.destroy();
		expect(film.isClosed).toBe(true);
		expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:film");
		media.playTo(29);
		await settle();
		expect(ranges()[0]).toEqual([[0, 30]]);
	});
});
