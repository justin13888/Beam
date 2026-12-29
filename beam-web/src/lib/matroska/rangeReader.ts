/**
 * Reads ranges of a file over HTTP for the demuxer, which asks for a little at
 * a time and waits for each answer.
 *
 * Each request costs a round trip, so one fetches more than was asked for:
 * little after a jump, when most of what follows may not be wanted, and more
 * for as long as reading goes straight on, up to what the connection delivers
 * in about half a second. No more than that, because a request cannot be
 * called off once the viewer seeks.
 */
import { DemuxError } from "./demuxer";

const SMALLEST_REQUEST = 128 * 1024;
const LARGEST_REQUEST = 4 * 1024 * 1024;
const REQUEST_SECONDS = 0.5;

/** The bytes a range request brought, or why it brought none. */
export type RangeResponse =
	{ bytes: Uint8Array } | { status: number } | { problem: string };

/** Fetches `length` bytes from `offset`, waiting for them. */
export type RequestRange = (offset: number, length: number) => RangeResponse;

/** How the file is arriving. */
export interface Transfer {
	/** What the connection delivered over the latest request, its round trip
	 * included. */
	bitsPerSecond: number;
}

export class RangeReader {
	/** Null until something has arrived. */
	transfer: Transfer | null = null;
	readonly #size: number;
	readonly #request: RequestRange;
	readonly #nowMs: () => number;
	#start = 0;
	#bytes: Uint8Array = new Uint8Array();
	#requestSize = SMALLEST_REQUEST;

	constructor(size: number, request: RequestRange, nowMs: () => number) {
		this.#size = size;
		this.#request = request;
		this.#nowMs = nowMs;
	}

	read(offset: number, length: number): Uint8Array {
		const out = new Uint8Array(length);
		let done = 0;
		while (done < length) {
			const position = offset + done;
			const isHeld =
				position >= this.#start && position < this.#start + this.#bytes.length;
			if (!isHeld) this.#fetch(position, length - done);
			const from = position - this.#start;
			const part = this.#bytes.subarray(from, from + length - done);
			out.set(part, done);
			done += part.length;
		}
		return out;
	}

	#fetch(offset: number, needed: number): void {
		const isNext = offset === this.#start + this.#bytes.length;
		if (!isNext) this.#requestSize = SMALLEST_REQUEST;
		const length = Math.min(
			Math.max(this.#requestSize, needed),
			this.#size - offset,
		);
		const since = this.#nowMs();
		const response = this.#request(offset, length);
		if ("problem" in response) {
			throw new DemuxError("source", response.problem);
		}
		if ("status" in response) {
			throw new DemuxError(
				"source",
				`the server answered ${response.status}`,
				response.status,
			);
		}
		if (response.bytes.length !== length) {
			throw new DemuxError("source", "the server sent a different range");
		}
		const seconds = Math.max(this.#nowMs() - since, 1) / 1000;
		this.transfer = { bitsPerSecond: (length * 8) / seconds };
		this.#requestSize = Math.min(
			Math.max((length / seconds) * REQUEST_SECONDS, SMALLEST_REQUEST),
			this.#requestSize * 2,
			LARGEST_REQUEST,
		);
		this.#requestSize = Math.round(this.#requestSize);
		this.#start = offset;
		this.#bytes = response.bytes;
	}
}

/** How long a request may take. A connection that delivers less than the
 * smallest request in this time could not play the file either. */
const TIMEOUT_MS = 15_000;

/**
 * Range requests for `url` with the viewer's session, waiting for each: only a
 * worker may. `XMLHttpRequest` is what a worker has for that.
 */
export function requestRangesOf(url: string): RequestRange {
	return (offset, length) => {
		const request = new XMLHttpRequest();
		request.open("GET", url, false);
		request.withCredentials = true;
		request.responseType = "arraybuffer";
		request.timeout = TIMEOUT_MS;
		request.setRequestHeader("Range", `bytes=${offset}-${offset + length - 1}`);
		try {
			request.send();
		} catch (error) {
			return { problem: `the request failed: ${error}` };
		}
		// 200 is the whole file, from a server or a proxy without ranges.
		if (request.status !== 206) return { status: request.status };
		return { bytes: new Uint8Array(request.response as ArrayBuffer) };
	};
}
