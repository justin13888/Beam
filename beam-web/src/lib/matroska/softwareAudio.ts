/**
 * The decoders for the sound a browser may have none for: AC-3 and DTS, as
 * `scripts/build-audio-wasm.sh` builds them (ADR-0027). This is the JavaScript
 * half of `scripts/audio-wasm.c`; the two change together.
 *
 * It is downloaded only when a track needs it, and the demuxer calls it for
 * each of the track's frames.
 */

/** A codec the module decodes, by FFmpeg's name for it. */
export type SoftwareCodec = "ac3" | "dts";

export interface DecodedFrame {
	/** Samples each channel has in a second. */
	rate: number;
	/** Which channels there are, a bit for each. */
	layout: number;
	/** How many samples each channel has. */
	count: number;
	/** The channels' samples for each moment in turn. Good until the next call. */
	samples: Float32Array;
}

interface Exports {
	memory: WebAssembly.Memory;
	_initialize(): void;
	open(isDts: number): number;
	input(size: number): number;
	decode(): number;
	samples(): number;
	rate(): number;
	layout(): number;
	reset(): void;
}

/** What a C library asks of a system there is none of here: "bad descriptor",
 * which is how it learns that no files are open. */
const WASI_BADF = 8;

export class SoftwareAudio {
	readonly #module: WebAssembly.Module;
	readonly #codec: SoftwareCodec;
	#exports: Exports | null;

	constructor(module: WebAssembly.Module, codec: SoftwareCodec) {
		this.#module = module;
		this.#codec = codec;
		this.#exports = this.#start();
	}

	/** The sound in one frame, or null where it is damaged. */
	decode(frame: Uint8Array): DecodedFrame | null {
		try {
			this.#exports ??= this.#start();
			const { memory, input, decode, samples, rate, layout } = this.#exports;
			const target = input(frame.length);
			if (target === 0) return null;
			new Uint8Array(memory.buffer, target, frame.length).set(frame);
			const count = decode();
			if (count <= 0) return null;
			const channels = layout();
			return {
				rate: rate(),
				layout: channels,
				count,
				samples: new Float32Array(
					memory.buffer,
					samples(),
					count * bitsIn(channels),
				),
			};
		} catch {
			// The module trapped, and is finished with. The next frame gets a new one.
			this.#exports = null;
			return null;
		}
	}

	/** The next frame does not follow the last. */
	reset(): void {
		try {
			this.#exports?.reset();
		} catch {
			this.#exports = null;
		}
	}

	#start(): Exports {
		const imports: Record<string, Record<string, () => number>> = {};
		for (const { module, name } of WebAssembly.Module.imports(this.#module)) {
			imports[module] ??= {};
			imports[module][name] = () => WASI_BADF;
		}
		const instance = new WebAssembly.Instance(this.#module, imports);
		const exports = instance.exports as unknown as Exports;
		exports._initialize();
		if (!exports.open(this.#codec === "dts" ? 1 : 0)) {
			throw new Error(`no decoder for ${this.#codec}`);
		}
		return exports;
	}
}

function bitsIn(value: number): number {
	let count = 0;
	for (let left = value >>> 0; left !== 0; left >>>= 1) count += left & 1;
	return count;
}
