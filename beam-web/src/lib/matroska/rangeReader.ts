/**
 * Reads ranges of a file over HTTP for the demuxer, which asks for a little at
 * a time and waits for each answer.
 *
 * Each request costs a round trip, so one fetches more than was asked for:
 * little after a jump, when most of what follows may not be wanted, and more
 * for as long as reading goes straight on, up to what the connection delivers
 * in about half a second.
 *
 * While it goes straight on, longer requests run ahead of the demuxer, which is
 * given their bytes as they arrive. The next is made before the last has ended,
 * so the link is never idle for a round trip (ADR-0025). They are only ever a
 * head start. What did not arrive that way is asked for again by the read that
 * needs it, whose failure is the one reported.
 */
import { DemuxError } from "./demuxer";

const SMALLEST_REQUEST = 128 * 1024;
const LARGEST_REQUEST = 4 * 1024 * 1024;
const REQUEST_SECONDS = 0.5;

/** How long a request ahead of the demuxer is. One that is not wanted after all
 * is called off, so its length costs nothing. */
const REQUEST_AHEAD = 4 * 1024 * 1024;
/** The most held ahead of the demuxer, arrived or asked for. */
export const MOST_BYTES_AHEAD = 8 * 1024 * 1024;

/** The bytes a range request brought, or why it brought none. */
export type RangeResponse =
	{ bytes: Uint8Array } | { status: number } | { problem: string };

/** Fetches `length` bytes from `offset`, waiting for them. */
export type RequestRange = (offset: number, length: number) => RangeResponse;

/** The same without waiting: `onBytes` is given what arrives, as it does. Answers
 * with why there was no more, or null at the end, and at once when called off. */
export type RequestRangeAhead = (
	offset: number,
	length: number,
	signal: AbortSignal,
	onBytes: (bytes: Uint8Array) => void,
) => Promise<{ status: number } | { problem: string } | null>;

/** How the file is arriving. */
export interface Transfer {
	/** What the connection delivered lately, round trips included. */
	bitsPerSecond: number;
}

/** A stretch of the file, here or on its way. */
interface Piece {
	start: number;
	bytes: Uint8Array;
	/** How many of them have arrived. */
	arrived: number;
}

export class RangeReader {
	/** Null until something has arrived. */
	transfer: Transfer | null = null;
	readonly #size: number;
	readonly #request: RequestRange;
	readonly #requestAhead: RequestRangeAhead | null;
	readonly #nowMs: () => number;
	/** One after the other, without a gap. */
	#pieces: Piece[] = [];
	#calledOff = new AbortController();
	/** Has whoever waits for bytes look again. */
	#wake = () => {};
	/** What arrived since when, for the speed. Null while nothing is under way. */
	#window: { sinceMs: number; bytes: number } | null = null;
	/** Raised by `interrupt`. */
	#turn = 0;
	#requestSize = SMALLEST_REQUEST;
	/** Where the last read ended. */
	#position = 0;
	/** How much one step of the demuxer reads. 0 until one has been seen. */
	#stride = 0;

	constructor(
		size: number,
		request: RequestRange,
		nowMs: () => number,
		requestAhead: RequestRangeAhead | null = null,
	) {
		this.#size = size;
		this.#request = request;
		this.#requestAhead = requestAhead;
		this.#nowMs = nowMs;
	}

	read(offset: number, length: number): Uint8Array {
		const out = new Uint8Array(length);
		let done = 0;
		while (done < length) {
			const position = offset + done;
			const bytes =
				this.#held(position) ?? this.#fetch(position, length - done);
			const part = bytes.subarray(0, length - done);
			out.set(part, done);
			done += part.length;
		}
		this.#position = offset + length;
		return out;
	}

	/**
	 * Take a step of the demuxer that reads on from where the last one ended,
	 * once what it will probably read is here. Null where `interrupt` came first.
	 */
	async step<T>(act: () => T): Promise<T | null> {
		const turn = this.#turn;
		await this.#arrived();
		if (turn !== this.#turn) return null;
		const from = this.#position;
		const result = act();
		const read = this.#position - from;
		// A step that jumped says nothing of the next. Of those that did not, the
		// longest is remembered, and slowly forgotten.
		if (read > 0) this.#stride = Math.max(read, this.#stride * 0.9);
		if (this.#stride > 0) this.#readAhead();
		return result;
	}

	/** Call off what is under way: the demuxer is about to be sent elsewhere. */
	interrupt(): void {
		this.#turn += 1;
		this.#dropRequests();
	}

	#dropRequests(): void {
		this.#calledOff.abort();
		this.#calledOff = new AbortController();
		this.#window = null;
		const last = this.#pieces.findIndex(isUnderWay);
		if (last >= 0) {
			const { start, bytes, arrived } = this.#pieces[last];
			this.#pieces.length = last;
			if (arrived > 0) {
				this.#pieces.push({
					start,
					bytes: bytes.subarray(0, arrived),
					arrived,
				});
			}
		}
		this.#wake();
	}

	/** What is held from `position` on. */
	#held(position: number): Uint8Array | null {
		const piece = this.#pieces.find(
			({ start, arrived }) => position >= start && position < start + arrived,
		);
		return piece
			? piece.bytes.subarray(position - piece.start, piece.arrived)
			: null;
	}

	/** Get bytes the demuxer is waiting for, and answer them. */
	#fetch(offset: number, needed: number): Uint8Array {
		// Whatever was to bring them did not, or has yet to: this comes first.
		this.#dropRequests();
		if (offset !== this.#end()) this.#requestSize = SMALLEST_REQUEST;
		const length = Math.min(
			Math.max(this.#requestSize, needed),
			this.#size - offset,
		);
		const since = this.#nowMs();
		const bytes = checked(this.#request(offset, length), length);
		this.#measured(length, since);
		this.#pieces = [{ start: offset, bytes, arrived: length }];
		return bytes;
	}

	/** Where the last piece ends. */
	#end(): number {
		const last = this.#pieces.at(-1);
		return last ? last.start + last.bytes.length : 0;
	}

	/** Up to where everything held has arrived. */
	#arrivedTo(): number {
		const piece = this.#pieces.find(isUnderWay) ?? this.#pieces.at(-1);
		return piece ? piece.start + piece.arrived : 0;
	}

	/** Wait until the next step has what it will probably read, or it will not
	 * come this way. */
	async #arrived(): Promise<void> {
		const { signal } = this.#calledOff;
		const needed = Math.min(this.#position + this.#stride * 1.25, this.#size);
		while (!signal.aborted) {
			if (this.#stride > 0) this.#readAhead();
			if (!this.#pieces.some(isUnderWay) || this.#arrivedTo() >= needed) return;
			await new Promise<void>((resolve) => {
				this.#wake = resolve;
			});
		}
	}

	/** Ask for what follows, as far as that is allowed. */
	#readAhead(): void {
		this.#pieces = this.#pieces.filter(
			({ start, bytes }) => start + bytes.length >= this.#position,
		);
		const first = this.#pieces[0];
		// Only on from bytes that are here: the demuxer may be about to jump.
		if (!first || first.start > this.#position || !this.#requestAhead) return;
		const start = this.#end();
		// While there is much of the last to come, another would only slow it.
		if (start - this.#arrivedTo() > this.#requestSize) return;
		const length = Math.min(REQUEST_AHEAD, this.#size - start);
		const isTooFar = start + length > this.#position + MOST_BYTES_AHEAD;
		if (length <= 0 || isTooFar) return;
		this.#ask(start, length, this.#requestAhead);
	}

	async #ask(
		start: number,
		length: number,
		request: RequestRangeAhead,
	): Promise<void> {
		const { signal } = this.#calledOff;
		const piece = { start, bytes: new Uint8Array(length), arrived: 0 };
		this.#pieces.push(piece);
		this.#window ??= { sinceMs: this.#nowMs(), bytes: 0 };
		await request(start, length, signal, (bytes) => {
			if (signal.aborted) return;
			// More than was asked for is not the range that was.
			const wanted = bytes.subarray(0, length - piece.arrived);
			piece.bytes.set(wanted, piece.arrived);
			piece.arrived += wanted.length;
			this.#delivered(wanted.length);
			// The next before this one ends, whether or not anybody waits.
			this.#readAhead();
			this.#wake();
		});
		// Those after it are of no use without the rest of it.
		if (!signal.aborted && isUnderWay(piece)) this.#dropRequests();
	}

	/** Time what requests ahead bring, however many share the connection. */
	#delivered(length: number): void {
		if (!this.#window) return;
		const { sinceMs } = this.#window;
		this.#window.bytes += length;
		const isOver = this.#nowMs() - sinceMs >= REQUEST_SECONDS * 1000;
		if (isOver) this.#measured(this.#window.bytes, sinceMs);
		if (!this.#pieces.some(isUnderWay)) this.#window = null;
		else if (isOver) this.#window = { sinceMs: this.#nowMs(), bytes: 0 };
	}

	#measured(length: number, since: number): void {
		const seconds = Math.max(this.#nowMs() - since, 1) / 1000;
		this.transfer = { bitsPerSecond: (length * 8) / seconds };
		this.#requestSize = Math.round(
			Math.min(
				Math.max((length / seconds) * REQUEST_SECONDS, SMALLEST_REQUEST),
				Math.max(this.#requestSize, length * 2),
				LARGEST_REQUEST,
			),
		);
	}
}

const isUnderWay = ({ bytes, arrived }: Piece) => arrived < bytes.length;

function checked(response: RangeResponse, length: number): Uint8Array {
	if ("problem" in response) throw new DemuxError("source", response.problem);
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
	return response.bytes;
}

/** How long a request may take, or one ahead may bring nothing. A connection that
 * delivers less than the smallest request in this time could not play the file
 * either. */
const TIMEOUT_MS = 15_000;

const rangeOf = (offset: number, length: number) =>
	`bytes=${offset}-${offset + length - 1}`;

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
		request.setRequestHeader("Range", rangeOf(offset, length));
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

/** The same without waiting. */
export function requestRangesAheadOf(url: string): RequestRangeAhead {
	return async (offset, length, signal, onBytes) => {
		const tooSlow = new AbortController();
		let timer = 0;
		const expectBytes = () => {
			clearTimeout(timer);
			timer = self.setTimeout(() => tooSlow.abort(), TIMEOUT_MS);
		};
		expectBytes();
		try {
			const response = await fetch(url, {
				credentials: "include",
				headers: { Range: rangeOf(offset, length) },
				signal: AbortSignal.any([signal, tooSlow.signal]),
			});
			if (response.status !== 206 || !response.body) {
				await response.body?.cancel();
				return { status: response.status };
			}
			const body = response.body.getReader();
			for (;;) {
				const { done, value } = await body.read();
				if (done) return null;
				expectBytes();
				onBytes(value);
			}
		} catch (error) {
			return { problem: `the request failed: ${error}` };
		} finally {
			clearTimeout(timer);
		}
	};
}
