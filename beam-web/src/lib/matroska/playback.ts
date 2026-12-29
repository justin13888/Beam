/**
 * Plays a Matroska file through Media Source Extensions.
 *
 * The browser gets the file as fragmented MP4 from a demuxer in a worker
 * (`protocol.ts`), a second at a time and never far ahead of the viewer, so
 * what is held does not grow with the file. The media element is left to the
 * player it belongs to: this only feeds it, and follows where it goes.
 *
 * What is buffered is always one stretch. A seek outside it empties the
 * buffers and starts again from the keyframe before, rather than keeping
 * islands whose gaps would have to be found and filled later.
 */

import { bufferGoal } from "@/lib/buffering";
import { Recovery, readFailureForStatus } from "@/lib/playbackRecovery";
import {
	DemuxError,
	type MatroskaDescription,
	type MatroskaOutput,
	type MatroskaTrack,
	softwareCodec,
} from "./demuxer";
import {
	type DrawnFormat,
	DrawnSubtitles,
	PacketStore,
	startSubtitleWorker,
} from "./drawnSubtitles";
import {
	type MatroskaFile,
	type RemoteDemuxer,
	startDemuxer,
	type WorkerLike,
} from "./protocol";
import type { Transfer } from "./rangeReader";
import { cueText } from "./subtitles";

/** `MediaError`'s codes, which is how the player hears of a failure. */
const MEDIA_ERR_NETWORK = 2;
const MEDIA_ERR_DECODE = 3;
const MEDIA_ERR_SRC_NOT_SUPPORTED = 4;

/** What browsers let a page buffer of a film: Firefox and Safari about 100 MB,
 * Chromium 150. */
const QUOTA_BYTES = 100_000_000;
/** What `bufferGoal` takes for a player's memory, of which it holds a quarter
 * ahead: here two thirds of the quota, the rest being what was watched. */
const MEMORY_BYTES = (QUOTA_BYTES * 4 * 2) / 3;
/** How much of what was watched to keep, for a short step back. */
const BEHIND_SECS = 30;
/** What both come down to when the browser says its buffer is full. */
const TIGHT_SECS = 5;

/** Two stretches this close are one to a browser, which bridges a frame or
 * two. */
const BRIDGED_SECS = 0.2;
/** A picture that starts this much later than the film is jumped to. */
const LATE_START_SECS = 0.5;

export interface Caption {
	/** Which of the file's subtitle tracks, counting from 0. */
	subtitleIndex: number;
	start: number;
	end: number;
	/** WebVTT cue text. */
	text: string;
}

/** The tracks the demuxer cannot read out of a file, each with why, by its
 * place among the file's tracks of that kind, counting from 0. */
export interface RefusedTracks {
	audio: ReadonlyMap<number, string>;
	subtitles: ReadonlyMap<number, string>;
}

export interface MatroskaPlaybackEvents {
	/** What the server could not know from the codecs alone: told once, when the
	 * file has been read. */
	onRefusedTracks(refused: RefusedTracks): void;
	/** A subtitle was read. The same one comes again when the viewer goes back
	 * over it. */
	onCaption(caption: Caption): void;
	/** Which audio track plays, counting from 0: told once the file has been
	 * read, and whenever the browser refuses the one asked for. */
	onAudioTrack(audioIndex: number | null): void;
	/** Which subtitle track is drawn over the film, or none: told whenever that
	 * changes. Until then, and where drawing fails, its text is all there is. */
	onDrawnSubtitle(subtitleIndex: number | null): void;
	/** A read failed and will be tried again. `isVisible` says that nothing is
	 * left to play meanwhile. */
	onReadFailed(isVisible: boolean): void;
	/** Reads that failed go through again. */
	onReadsGoOn(): void;
	/** Playback cannot go on, with `MediaError`'s code. Told once everything
	 * read before the failure has been played. */
	onError(mediaErrorCode: number): void;
}

/** One track's buffer. */
interface Lane {
	kind: "video" | "audio";
	track: MatroskaTrack;
	/** The browser has no decoder for it, and gets it decoded, as FLAC. */
	isDecoded: boolean;
	buffer: SourceBuffer;
	/** The track whose initialisation segment the buffer has. */
	described: MatroskaTrack | null;
}

/** Reading has to begin somewhere else. */
interface Restart {
	at: number;
	/** Whether what is buffered stays, because reading goes on from its end. */
	keepsBuffer: boolean;
	/** Whether to seek the element to where it already is. One that has lost
	 * what it was playing goes on only after a seek. */
	reseats: boolean;
}

export class MatroskaPlayback {
	/** What to give the media element. */
	readonly src: string;

	readonly #file: MatroskaFile;
	readonly #media: () => HTMLVideoElement | null;
	readonly #events: MatroskaPlaybackEvents;
	readonly #mediaSource = new MediaSource();
	readonly #listeners = new AbortController();
	readonly #demuxer: RemoteDemuxer;

	#audioIndex: number | null;
	#description: MatroskaDescription | null = null;
	#lanes: Lane[] = [];
	#restart: Restart | null = { at: 0, keepsBuffer: false, reseats: false };
	/** Where a seek is waiting for its first data. */
	#awaited: number | null = null;
	/** When each keyframe buffered is shown. */
	#keyframes: number[] = [];
	/** What the browser had no room for. */
	#held: { lane: Lane; bytes: Uint8Array<ArrayBuffer> } | null = null;
	#aheadSecs: number;
	#behindSecs: number;
	#isAtEnd = false;
	#isBusy = false;
	readonly #recovery = new Recovery();
	#retry: ReturnType<typeof setTimeout> | null = null;
	/** The page was told of a failed read, and of none since that went through. */
	#isReadFailing = false;
	#failure: number | null = null;
	#hasToldFailure = false;
	#isDestroyed = false;

	readonly #startSubtitles: () => WorkerLike;
	readonly #packets = new PacketStore();
	/** The subtitle track asked to be drawn, and where. */
	#drawnIndex: number | null = null;
	#host: HTMLElement | null = null;
	#drawn: DrawnSubtitles | null = null;
	/** The tracks that could not be drawn, though they can be read. */
	readonly #undrawn = new Map<number, string>();
	/** The audio tracks that could not be decoded here, though they looked it. */
	readonly #undecoded = new Map<number, string>();

	/** `media` finds the element `src` was given to, once it has been. */
	constructor(
		file: MatroskaFile,
		audioIndex: number | null,
		media: () => HTMLVideoElement | null,
		events: MatroskaPlaybackEvents,
		isMetered = false,
		start: () => RemoteDemuxer = startDemuxer,
		startSubtitles: () => WorkerLike = startSubtitleWorker,
	) {
		this.#startSubtitles = startSubtitles;
		this.#file = file;
		this.#audioIndex = audioIndex;
		this.#media = media;
		this.#events = events;
		const { sizeBytes, durationSecs } = file;
		const averageBps = durationSecs ? (sizeBytes * 8) / durationSecs : null;
		const goal = bufferGoal(averageBps, MEMORY_BYTES, isMetered);
		this.#aheadSecs = goal.aheadMs / 1000;
		this.#behindSecs = Math.min(BEHIND_SECS, this.#aheadSecs / 2);
		this.#demuxer = start();
		this.src = URL.createObjectURL(this.#mediaSource);
		this.#mediaSource.addEventListener("sourceopen", () => this.#attached(), {
			once: true,
		});
	}

	/** How the file is arriving; null until some of it has. */
	get transfer(): Transfer | null {
		return this.#demuxer.transfer;
	}

	/** Try a failed read again now, if one is waiting to be. Answers whether one
	 * was. */
	readAgain(): boolean {
		if (this.#retry === null) return false;
		clearTimeout(this.#retry);
		this.#retry = null;
		this.#recovery.networkReturned();
		this.#resume();
		return true;
	}

	/** Play another of the file's audio tracks from here on. */
	selectAudio(audioIndex: number | null): void {
		if (audioIndex === this.#audioIndex) return;
		this.#audioIndex = audioIndex;
		const lane = this.#lanes.find((lane) => lane.kind === "audio");
		const playable = this.#playableAudio();
		if (!lane || !playable) return;
		this.#audioIndex = playable.index;
		if (playable.index !== audioIndex) {
			this.#events.onAudioTrack(playable.index);
		}
		if (playable.track === lane.track) return;
		lane.track = playable.track;
		lane.isDecoded = playable.isDecoded;
		this.#restartAt(this.#now(), { reseats: true });
	}

	/** Draw one of the file's subtitle tracks in `host`, over the film, or none.
	 * One whose text the player shows itself is not drawn. */
	drawSubtitle(subtitleIndex: number | null, host: HTMLElement | null): void {
		if (subtitleIndex === this.#drawnIndex && host === this.#host) return;
		this.#drawnIndex = subtitleIndex;
		this.#host = host;
		void this.#startDrawing();
	}

	destroy(): void {
		this.#isDestroyed = true;
		this.#drawn?.destroy();
		if (this.#retry !== null) clearTimeout(this.#retry);
		this.#listeners.abort();
		this.#demuxer.close();
		URL.revokeObjectURL(this.src);
	}

	/** Start on the subtitle track asked for, in place of any other. */
	async #startDrawing(): Promise<void> {
		if (this.#drawn) {
			this.#drawn.destroy();
			this.#drawn = null;
			this.#events.onDrawnSubtitle(null);
		}
		const [index, host] = [this.#drawnIndex, this.#host];
		const track = this.#subtitles()[index ?? -1];
		const format = track && drawnFormat(track);
		const media = this.#media();
		if (index === null || !host || !format || !media) return;
		if (this.#undrawn.has(index)) return;
		const isStillWanted = () =>
			!this.#isDestroyed &&
			this.#drawnIndex === index &&
			this.#host === host &&
			!this.#drawn;
		const failed = () => {
			this.#drawn = null;
			this.#undrawn.set(index, "it could not be drawn");
			this.#events.onDrawnSubtitle(null);
			this.#tellRefused();
		};
		try {
			const header = await this.#demuxer.codecPrivate(track.number);
			if (!isStillWanted()) return;
			this.#drawn = new DrawnSubtitles(
				host,
				media,
				{ format, header, file: this.#file },
				{
					onReady: () => this.#events.onDrawnSubtitle(index),
					onFailed: failed,
				},
				this.#startSubtitles,
			);
			for (const packet of this.#packets.of(index)) this.#drawn.add(packet);
		} catch {
			if (isStillWanted()) failed();
		}
	}

	#subtitles(): MatroskaTrack[] {
		const tracks = this.#description?.tracks ?? [];
		return tracks.filter((track) => track.kind === "subtitle");
	}

	/** Say which tracks there is nothing to be had of, and why. */
	#tellRefused(): void {
		if (!this.#description) return;
		const subtitles = this.#subtitles();
		const lost = [...this.#undrawn].filter(([index]) => {
			// Styled ones still have their text.
			return subtitles[index]?.pictures !== undefined;
		});
		this.#events.onRefusedTracks({
			audio: new Map([
				...refusedTracks(this.#description, "audio"),
				...this.#undecoded,
			]),
			subtitles: new Map([
				...refusedTracks(this.#description, "subtitle"),
				...lost,
			]),
		});
	}

	#attached(): void {
		const media = this.#media();
		if (!media || this.#isDestroyed) return;
		const { signal } = this.#listeners;
		media.addEventListener("seeking", () => this.#sought(), { signal });
		media.addEventListener("waiting", () => this.#wake(), { signal });
		media.addEventListener("timeupdate", () => this.#wake(), { signal });
		this.#wake();
	}

	#now(): number {
		return this.#media()?.currentTime ?? 0;
	}

	#sought(): void {
		const now = this.#now();
		if (this.#aheadOf(now) === null && now !== this.#awaited) {
			this.#forgetPictures();
			this.#restartAt(now, {});
		}
		this.#wake();
	}

	/** What was read before a seek says nothing of what is on the screen after
	 * it: a picture stays until the file takes it away, which may be in the part
	 * passed over. Text has its own end. */
	#forgetPictures(): void {
		for (const [index, { pictures }] of this.#subtitles().entries()) {
			if (!pictures) continue;
			this.#packets.forget(index);
			if (index === this.#drawnIndex) this.#drawn?.forget();
		}
	}

	/** Begin again at `at`, whatever went wrong elsewhere in the file. */
	#restartAt(at: number, how: Partial<Restart>): void {
		this.#restart = { at, keepsBuffer: false, reseats: false, ...how };
		if (this.#retry !== null) clearTimeout(this.#retry);
		this.#retry = null;
		this.#recovery.recovered();
		this.#failure = null;
		if (this.#isBusy) void this.#demuxer.interrupt().catch(() => {});
		this.#wake();
	}

	/** Something may have changed: read on if there is reason to. */
	#wake(): void {
		if (this.#isDestroyed) return;
		this.#tellFailure();
		if (this.#isBusy || this.#retry !== null || this.#failure !== null) return;
		this.#isBusy = true;
		void this.#run().finally(() => {
			this.#isBusy = false;
		});
	}

	async #run(): Promise<void> {
		try {
			while (!this.#isDestroyed && (await this.#step()));
		} catch (error) {
			this.#failed(error);
		}
	}

	/** Do the next thing there is to do; false when there is nothing. */
	async #step(): Promise<boolean> {
		if (!this.#description) {
			await this.#open();
			return true;
		}
		if (this.#restart) {
			await this.#begin(this.#restart);
			return true;
		}
		if (this.#held) {
			const { lane, bytes } = this.#held;
			this.#held = null;
			return this.#append(lane, bytes);
		}
		if (this.#isAtEnd) return false;
		this.#mendGap();
		if (this.#restart) return true;
		if ((this.#aheadOf(this.#now()) ?? 0) >= this.#aheadSecs) {
			return false;
		}

		const output = await this.#demuxer.next();
		// The viewer went elsewhere meanwhile, and this is from before.
		if (this.#restart || this.#isDestroyed || !output) return true;
		switch (output.type) {
			case "end":
				this.#isAtEnd = true;
				this.#mediaSource.endOfStream();
				return true;
			case "caption":
				this.#tellCaption(output);
				return true;
			case "segment": {
				const lane = this.#lanes.find(
					({ track }) => track.number === output.track,
				);
				if (!lane) return true;
				if (lane.kind === "video") this.#keyframes.push(...output.keyframes);
				await this.#evict(this.#behindSecs);
				const isTaken = await this.#append(lane, output.bytes);
				this.#skipLateStart();
				return isTaken;
			}
		}
	}

	async #open(): Promise<void> {
		const description = await this.#demuxer.open(this.#file);
		if (this.#isDestroyed) return;
		const video = description.tracks.find((track) =>
			isPlayable(track, "video"),
		);
		if (!video) throw new UnsupportedError();
		this.#description = description;
		if (description.duration) {
			this.#mediaSource.duration = description.duration;
		}
		const audio = this.#playableAudio();
		this.#audioIndex = audio?.index ?? null;
		this.#lanes = [video, audio?.track]
			.filter((track) => track !== undefined)
			.map((track) => ({
				kind: track === video ? ("video" as const) : ("audio" as const),
				track,
				isDecoded: track === audio?.track && audio.isDecoded,
			}))
			.map((lane) => ({
				...lane,
				buffer: this.#mediaSource.addSourceBuffer(mimeType(lane)),
				described: null,
			}));
		this.#tellRefused();
		this.#events.onAudioTrack(this.#audioIndex);
		void this.#startDrawing();
	}

	/** The audio track asked for, or the first the browser plays, or the first
	 * that can be decoded for it. */
	#playableAudio(): {
		index: number;
		track: MatroskaTrack;
		isDecoded: boolean;
	} | null {
		const playable = (this.#description?.tracks ?? [])
			.filter((track) => track.kind === "audio")
			.map((track, index) => ({
				index,
				track,
				isDecoded: !isPlayable(track, "audio"),
			}))
			.filter(
				({ index, track, isDecoded }) =>
					!isDecoded || (canDecode(track) && !this.#undecoded.has(index)),
			);
		return (
			playable.find(({ index }) => index === this.#audioIndex) ??
			playable.find(({ isDecoded }) => !isDecoded) ??
			playable[0] ??
			null
		);
	}

	async #begin(restart: Restart): Promise<void> {
		this.#held = null;
		this.#isAtEnd = false;
		if (!restart.keepsBuffer) {
			this.#keyframes = [];
			this.#awaited = restart.at;
			for (const { buffer } of this.#lanes) {
				if (buffer.buffered.length === 0) continue;
				await settled(buffer, () => buffer.remove(0, Number.POSITIVE_INFINITY));
			}
		}
		const lane = (kind: Lane["kind"]) =>
			this.#lanes.find((lane) => lane.kind === kind);
		const audio = lane("audio");
		// What is tried now: the viewer may change the lane's track meanwhile.
		const tried = audio?.isDecoded ? audio.track : null;
		try {
			await this.#demuxer.select(
				lane("video")?.track.number ?? 0,
				audio?.track.number ?? null,
				tried && softwareCodec(tried),
			);
		} catch (error) {
			const isUndecoded =
				error instanceof DemuxError && error.kind !== "source";
			if (!audio || !tried || !isUndecoded) throw error;
			// The film goes on without it: this is begun again.
			this.#giveUpOn(audio, tried);
			return;
		}
		await this.#demuxer.seek(restart.at);
		// Unless the viewer asked for somewhere else meanwhile. Only now, so that
		// a read that fails begins all of it again.
		if (this.#restart !== restart) return;
		this.#restart = null;
		const media = this.#media();
		if (restart.reseats && media) {
			this.#awaited = media.currentTime;
			media.currentTime = this.#awaited;
		}
	}

	/** Play another audio track in place of `tried`, which does not decode, or
	 * none. A lane the viewer has since given another track keeps that one. */
	#giveUpOn(lane: Lane, tried: MatroskaTrack): void {
		const tracks = this.#description?.tracks ?? [];
		const audio = tracks.filter((track) => track.kind === "audio");
		this.#undecoded.set(audio.indexOf(tried), "it could not be decoded");
		if (lane.track !== tried) {
			this.#tellRefused();
			return;
		}
		const next = this.#playableAudio();
		if (next) {
			lane.track = next.track;
			lane.isDecoded = next.isDecoded;
		} else {
			this.#mediaSource.removeSourceBuffer(lane.buffer);
			this.#lanes = this.#lanes.filter((other) => other !== lane);
		}
		this.#audioIndex = next?.index ?? null;
		this.#tellRefused();
		this.#events.onAudioTrack(this.#audioIndex);
	}

	/** Hand bytes to a track's buffer; false when there is no room for them
	 * until the viewer has watched some more. */
	async #append(lane: Lane, bytes: Uint8Array<ArrayBuffer>): Promise<boolean> {
		const { buffer, track } = lane;
		if (lane.described !== track) {
			const description = await this.#demuxer.initSegment(track.number);
			if (this.#restart || this.#isDestroyed) return true;
			// Also before the first: the track may have changed since the buffer
			// was made.
			buffer.changeType(mimeType(lane));
			await settled(buffer, () => buffer.appendBuffer(description));
			lane.described = track;
		}
		const append = () => settled(buffer, () => buffer.appendBuffer(bytes));
		try {
			await append();
		} catch (error) {
			if (!isFull(error)) throw error;
			this.#aheadSecs = Math.max(this.#aheadSecs / 2, TIGHT_SECS);
			if (await this.#evict(TIGHT_SECS)) {
				this.#held = { lane, bytes };
				return true;
			}
			this.#held = { lane, bytes };
			return false;
		}
		this.#recovery.recovered();
		if (this.#isReadFailing) {
			this.#isReadFailing = false;
			this.#events.onReadsGoOn();
		}
		if (this.#aheadOf(this.#now()) !== null) this.#awaited = null;
		return true;
	}

	/** Let go of what was watched more than `keepSecs` ago; whether there was
	 * any. Only up to a keyframe: a browser drops every frame that depends on
	 * one it drops, which could reach the viewer. */
	async #evict(keepSecs: number): Promise<boolean> {
		const limit = this.#now() - keepSecs;
		const cut = this.#keyframes.filter((time) => time <= limit).at(-1) ?? 0;
		const lanes = this.#lanes.filter(({ buffer: { buffered } }) => {
			return buffered.length > 0 && buffered.start(0) < cut - BRIDGED_SECS;
		});
		for (const { buffer } of lanes) {
			await settled(buffer, () => buffer.remove(0, cut));
		}
		this.#keyframes = this.#keyframes.filter((time) => time >= cut);
		return lanes.length > 0;
	}

	/** How much is buffered after `time`, or null where nothing is there. */
	#aheadOf(time: number): number | null {
		let ahead = Number.POSITIVE_INFINITY;
		if (this.#lanes.length === 0) return null;
		for (const { buffer } of this.#lanes) {
			let end: number | null = null;
			for (let i = 0; i < buffer.buffered.length; i++) {
				const reached = end ?? time;
				if (
					buffer.buffered.start(i) <= reached + BRIDGED_SECS &&
					buffer.buffered.end(i) >= reached - BRIDGED_SECS
				) {
					end = buffer.buffered.end(i);
				}
			}
			if (end === null) return null;
			ahead = Math.min(ahead, end - time);
		}
		return ahead;
	}

	/** Playback stands where nothing is buffered though no seek took it there:
	 * a browser may drop what it holds for reasons of its own. */
	#mendGap(): void {
		const media = this.#media();
		if (!media || media.seeking || media.paused || this.#awaited !== null) {
			return;
		}
		if (media.readyState > HAVE_CURRENT_DATA) return;
		const isStarting = this.#lanes.some(
			({ buffer }) => buffer.buffered.length === 0,
		);
		if (isStarting || this.#aheadOf(media.currentTime) !== null) return;
		this.#restart = {
			at: media.currentTime,
			keepsBuffer: false,
			reseats: true,
		};
	}

	/** A film whose first picture comes later than its beginning has nothing to
	 * show there, and a browser waits for it for good. */
	#skipLateStart(): void {
		const media = this.#media();
		const first = this.#keyframes[0];
		if (!media || first === undefined || this.#awaited === null) return;
		if (first <= media.currentTime + LATE_START_SECS) return;
		this.#awaited = first;
		media.currentTime = first;
	}

	#tellCaption(output: Extract<MatroskaOutput, { type: "caption" }>): void {
		const subtitles = this.#subtitles();
		const subtitleIndex = subtitles.findIndex(
			(track) => track.number === output.track,
		);
		const track = subtitles[subtitleIndex];
		if (!track) return;
		const { start, end, bytes } = output;
		if (drawnFormat(track) && bytes.length > 0) {
			const packet = { start, end, bytes };
			const isNew = this.#packets.add(subtitleIndex, packet);
			if (isNew && subtitleIndex === this.#drawnIndex) this.#drawn?.add(packet);
		}
		if (!track.text || end === null) return;
		const text = cueText(track.text, new TextDecoder().decode(bytes));
		if (text !== "" && end > start) {
			this.#events.onCaption({ subtitleIndex, start, end, text });
		}
	}

	#failed(error: unknown): void {
		if (this.#isDestroyed) return;
		// The element failed of its own accord, and has said so itself.
		if (this.#media()?.error) return;
		if (error instanceof DemuxError && error.kind === "source") {
			const { status } = error;
			const step = this.#recovery.readFailed(
				performance.now(),
				Math.max(this.#aheadOf(this.#now()) ?? 0, 0) * 1000,
				status ? readFailureForStatus(status) : "no_answer",
			);
			if (step.kind === "retry") {
				this.#isReadFailing = true;
				this.#events.onReadFailed(step.isVisible);
				this.#retry = setTimeout(() => {
					this.#retry = null;
					this.#resume();
				}, step.afterMs);
				return;
			}
		}
		this.#failure =
			error instanceof UnsupportedError
				? MEDIA_ERR_SRC_NOT_SUPPORTED
				: error instanceof DemuxError && error.kind === "source"
					? MEDIA_ERR_NETWORK
					: MEDIA_ERR_DECODE;
		this.#hasToldFailure = false;
		this.#tellFailure();
	}

	/** Read on after a failure, from the end of what arrived before it. */
	#resume(): void {
		const now = this.#now();
		const ahead = this.#aheadOf(now);
		if (this.#description && !this.#restart) {
			this.#restart = {
				at: now + (ahead ?? 0),
				keepsBuffer: ahead !== null,
				reseats: false,
			};
		}
		this.#wake();
	}

	/** Say that playback failed, once there is nothing left to play. */
	#tellFailure(): void {
		if (this.#failure === null || this.#hasToldFailure) return;
		const RUN_OUT_SECS = 0.5;
		if ((this.#aheadOf(this.#now()) ?? 0) > RUN_OUT_SECS) return;
		this.#hasToldFailure = true;
		this.#events.onError(this.#failure);
	}
}

/** What sound decoded here is handed over as (`beam-demux/src/fmp4/decoded.rs`). */
export const DECODED_AUDIO = 'audio/mp4; codecs="flac"';

/** `HTMLMediaElement.HAVE_CURRENT_DATA`: there is a picture and no next one. */
const HAVE_CURRENT_DATA = 2;

/** The file has no video this browser decodes. */
class UnsupportedError extends Error {}

function refusedTracks(
	{ tracks }: MatroskaDescription,
	kind: MatroskaTrack["kind"],
): ReadonlyMap<number, string> {
	return new Map(
		tracks
			.filter((track) => track.kind === kind)
			.flatMap((track, index) =>
				track.problem === undefined || canDecode(track)
					? []
					: [[index, track.problem] as const],
			),
	);
}

function mimeType({
	track,
	isDecoded,
}: Pick<Lane, "track" | "isDecoded">): string {
	return isDecoded
		? DECODED_AUDIO
		: `${track.kind}/mp4; codecs="${track.codec}"`;
}

/** Whether a track the browser cannot decode can be decoded for it. */
function canDecode(track: MatroskaTrack): boolean {
	return !!track.isDecodable && MediaSource.isTypeSupported(DECODED_AUDIO);
}

/** How a subtitle track is drawn, where it is one that needs to be. */
function drawnFormat(track: MatroskaTrack): DrawnFormat | undefined {
	return track.text === "ass" ? "ass" : track.pictures;
}

function isPlayable(track: MatroskaTrack, kind: Lane["kind"]): boolean {
	return (
		track.kind === kind &&
		track.codec !== undefined &&
		MediaSource.isTypeSupported(mimeType({ track, isDecoded: false }))
	);
}

function isFull(error: unknown): boolean {
	return error instanceof DOMException && error.name === "QuotaExceededError";
}

/** Start something on a buffer, and wait until the buffer is done with it. */
function settled(buffer: SourceBuffer, act: () => void): Promise<void> {
	return new Promise((resolve, reject) => {
		const listeners = new AbortController();
		const { signal } = listeners;
		const done = () => {
			listeners.abort();
			resolve();
		};
		const failed = () => {
			listeners.abort();
			reject(new DemuxError("malformed", "the browser refused the data"));
		};
		buffer.addEventListener("updateend", done, { signal });
		buffer.addEventListener("error", failed, { signal });
		try {
			act();
		} catch (error) {
			listeners.abort();
			reject(error);
		}
	});
}
