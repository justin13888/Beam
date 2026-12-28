/**
 * The Matroska demuxer, as `beam-demux` builds it for the browser: a file goes
 * in through a function that reads a range of it, and fragmented MP4 comes out
 * (ADR-0025).
 *
 * This is the JavaScript half of `beam-demux/src/wasm.rs`; the two change
 * together. It runs wherever it is put, which is a worker (`worker.ts`):
 * reading blocks.
 */

import type { SoftwareAudio, SoftwareCodec } from "./softwareAudio";

/** A track of the file, and what the browser can be given of it. */
export interface MatroskaTrack {
	number: number;
	kind: "video" | "audio" | "subtitle" | "other";
	/** The RFC 6381 string of a track that comes out as fragmented MP4. */
	codec?: string;
	/** The format of a track that comes out as text. */
	text?: TextFormat;
	/** The format of a track that comes out as pictures. */
	pictures?: PictureFormat;
	/** Its sound can be decoded here, where the browser has no decoder. */
	isDecodable?: true;
	/** Why a track does not come out at all. */
	problem?: string;
}

export type TextFormat = "subrip" | "ass" | "webvtt";
export type PictureFormat = "pgs" | "vobsub";

export interface MatroskaDescription {
	/** In seconds, where it is known. */
	duration: number | null;
	/** In the order the file declares them. */
	tracks: MatroskaTrack[];
}

/** Something read out of the file, in the order it is stored. */
export type MatroskaOutput =
	| {
			type: "segment";
			track: number;
			/** When each keyframe in it is shown, in seconds. */
			keyframes: number[];
			bytes: Uint8Array<ArrayBuffer>;
	  }
	| {
			type: "caption";
			track: number;
			start: number;
			/** Null for pictures the file gives no end. */
			end: number | null;
			/** The bytes are a zlib stream (`inflate.ts`). */
			isDeflated: boolean;
			/** The text or the pictures as the file stores them. */
			bytes: Uint8Array<ArrayBuffer>;
	  }
	| { type: "end" };

/** Reading failed: the `source` could not be read, which may pass, or the file
 * is `malformed`, which will not. */
export class DemuxError extends Error {
	override name = "DemuxError";
	constructor(
		readonly kind: "source" | "malformed",
		detail: string,
		/** The HTTP status the server refused a read with. */
		readonly status?: number,
	) {
		super(detail);
	}
}

/** Where a font attached to the file is. */
export interface AttachedFont {
	offset: number;
	length: number;
}

/** Reads exactly `length` bytes from `offset`, or throws. */
export type ReadRange = (offset: number, length: number) => Uint8Array;

interface Exports {
	memory: WebAssembly.Memory;
	open(length: number, duration: number): number;
	select(video: number, audio: number): number;
	select_decoded(video: number, audio: number): number;
	codec_private(track: number): number;
	fonts(): number;
	init_segment(track: number): number;
	seek(seconds: number): number;
	next(): number;
	meta_ptr(): number;
	meta_len(): number;
	data_ptr(): number;
	data_len(): number;
}

/** Where the frame is, how long it is, where its samples go, how many fit, and
 * where its rate and its layout go. */
type DecodeArgs = [number, number, number, number, number, number];

/** Which decoder a track whose sound is decoded here needs. */
export function softwareCodec({ codec }: MatroskaTrack): SoftwareCodec {
	return codec === "ac-3" ? "ac3" : "dts";
}

export class Demuxer {
	readonly #exports: Exports;
	#readError: unknown = null;
	#audio: SoftwareAudio | null = null;

	/** One file, through one instance of the module. */
	constructor(module: WebAssembly.Module, read: ReadRange) {
		const readAt = (offset: number, length: number, target: number) => {
			try {
				const bytes = read(offset, length);
				// Taken after the read: memory that grew has a new buffer.
				new Uint8Array(this.#exports.memory.buffer, target, length).set(bytes);
				return 1;
			} catch (error) {
				this.#readError = error;
				return 0;
			}
		};
		const instance = new WebAssembly.Instance(module, {
			env: {
				read_at: readAt,
				decode_audio: (...args: DecodeArgs) => this.#decodeAudio(...args),
				reset_audio: () => this.#audio?.reset(),
			},
		});
		this.#exports = instance.exports as unknown as Exports;
	}

	/** Open the file, `size` bytes long. `duration` stands in for one the file
	 * does not state. */
	open(size: number, duration: number | null): MatroskaDescription {
		this.#call(() => this.#exports.open(size, duration ?? 0));
		return this.#meta();
	}

	/** Read these tracks, by number, from the next `seek` on. Every
	 * subtitle track is read beside them. With a `decoder`, the sound comes out
	 * as FLAC. */
	select(
		video: number,
		audio: number | null,
		decoder: SoftwareAudio | null = null,
	): void {
		this.#audio = decoder;
		this.#call(() =>
			decoder && audio !== null
				? this.#exports.select_decoded(video, audio)
				: this.#exports.select(video, audio ?? 0),
		);
	}

	/** A subtitle track's styles or palette. */
	codecPrivate(track: number): Uint8Array<ArrayBuffer> {
		this.#call(() => this.#exports.codec_private(track));
		return this.#data();
	}

	/** Where the fonts attached to the file are. */
	fonts(): AttachedFont[] {
		this.#call(() => this.#exports.fonts());
		return this.#meta();
	}

	initSegment(track: number): Uint8Array<ArrayBuffer> {
		this.#call(() => this.#exports.init_segment(track));
		return this.#data();
	}

	/** Read on from the last keyframe at or before `seconds`, and say where that
	 * is. */
	seek(seconds: number): number {
		this.#call(() => this.#exports.seek(seconds));
		return this.#meta<{ landed: number }>().landed;
	}

	next(): MatroskaOutput {
		this.#call(() => this.#exports.next());
		const meta = this.#meta<{ type: string }>();
		return (
			meta.type === "end" ? meta : { ...meta, bytes: this.#data() }
		) as MatroskaOutput;
	}

	#decodeAudio(
		...[frame, length, target, room, rate, layout]: DecodeArgs
	): number {
		const memory = () => this.#exports.memory.buffer;
		const decoded = this.#audio?.decode(
			new Uint8Array(memory(), frame, length),
		);
		if (!decoded || decoded.samples.length > room) return 0;
		new Float32Array(memory(), target, room).set(decoded.samples);
		new Uint32Array(memory(), rate, 1)[0] = decoded.rate;
		new Uint32Array(memory(), layout, 1)[0] = decoded.layout;
		return decoded.count;
	}

	#call(call: () => number): void {
		this.#readError = null;
		let isOk: number;
		try {
			isOk = call();
		} catch (error) {
			// The module trapped. Nothing it was given should do that, and a
			// file that does is not one it can read.
			throw new DemuxError("malformed", `the demuxer stopped: ${error}`);
		}
		if (isOk) return;
		const { error, detail } = this.#meta<{
			error: DemuxError["kind"];
			detail: string;
		}>();
		if (error === "source" && this.#readError instanceof DemuxError) {
			throw this.#readError;
		}
		throw new DemuxError(error, detail);
	}

	#meta<T = MatroskaDescription>(): T {
		const { memory, meta_ptr, meta_len } = this.#exports;
		const bytes = new Uint8Array(memory.buffer, meta_ptr(), meta_len());
		return JSON.parse(new TextDecoder().decode(bytes));
	}

	/** A copy: the module reuses its own memory on the next call. */
	#data(): Uint8Array<ArrayBuffer> {
		const { memory, data_ptr, data_len } = this.#exports;
		return new Uint8Array(memory.buffer, data_ptr(), data_len()).slice();
	}
}
