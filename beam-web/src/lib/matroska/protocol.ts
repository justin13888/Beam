/**
 * How the page talks to the demuxer in its worker: one call at a time, each
 * answered by its number.
 */
import {
	DemuxError,
	type MatroskaDescription,
	type MatroskaOutput,
} from "./demuxer";
import type { Transfer } from "./rangeReader";
import type { SoftwareCodec } from "./softwareAudio";

/** The file to play. */
export interface MatroskaFile {
	url: string;
	sizeBytes: number;
	/** The server's idea of its length, for a file that does not say. */
	durationSecs: number | null;
}

/** What the worker answers, by the name of the call. */
export interface MatroskaCalls {
	open(file: MatroskaFile): MatroskaDescription;
	/** `softwareCodec` names the decoder to hand the sound over through, where
	 * the browser has none. */
	select(
		video: number,
		audio: number | null,
		softwareCodec: SoftwareCodec | null,
	): void;
	codecPrivate(track: number): Uint8Array<ArrayBuffer>;
	initSegment(track: number): Uint8Array<ArrayBuffer>;
	seek(seconds: number): number;
	/** Null where `interrupt` came first. */
	next(): MatroskaOutput | null;
	/** Answer a `next` under way at once: the viewer went elsewhere. */
	interrupt(): void;
}

type CallName = keyof MatroskaCalls;

export interface WorkerRequest {
	id: number;
	call: CallName;
	args: unknown[];
}

export type WorkerResponse = {
	id: number;
	/** How the file is arriving. Sent with every answer rather than asked for,
	 * because a worker waiting for a range answers nothing. */
	transfer?: Transfer | null;
} & (
	| { result: unknown }
	| { error: { kind: DemuxError["kind"]; detail: string; status?: number } }
);

/** The demuxer from the page's side. */
export type RemoteDemuxer = {
	[Name in CallName]: (
		...args: Parameters<MatroskaCalls[Name]>
	) => Promise<ReturnType<MatroskaCalls[Name]>>;
} & {
	/** How the file is arriving, as of the latest answer. */
	readonly transfer: Transfer | null;
	/** Stop at once, whatever it is doing. Calls under way never settle. */
	close(): void;
};

/** The part of a `Worker` this drives. */
export type WorkerLike = Pick<
	Worker,
	"postMessage" | "terminate" | "onmessage" | "onerror"
>;

/**
 * Calls the demuxer in the worker `start` gives, which is asked for at once.
 *
 * A worker whose script did not load says so once and never answers, so the next
 * call goes to a new one. No file is lost with it: it never opened any.
 */
export function remoteDemuxer(start: () => WorkerLike): RemoteDemuxer {
	const waiting = new Map<
		number,
		{ resolve(value: unknown): void; reject(error: Error): void }
	>();
	let lastId = 0;
	let transfer: Transfer | null = null;

	const launch = (): WorkerLike => {
		const launched = start();
		launched.onmessage = ({ data }: MessageEvent<WorkerResponse>) => {
			const call = waiting.get(data.id);
			waiting.delete(data.id);
			transfer = data.transfer ?? null;
			if ("error" in data) {
				const { kind, detail, status } = data.error;
				call?.reject(new DemuxError(kind, detail, status));
			} else {
				call?.resolve(data.result);
			}
		};
		// The script itself did not load or run, which is a request like any
		// other.
		launched.onerror = () => {
			launched.terminate();
			worker = null;
			for (const call of waiting.values()) {
				call.reject(new DemuxError("source", "the demuxer did not start"));
			}
			waiting.clear();
		};
		return launched;
	};
	let worker: WorkerLike | null = launch();

	const call =
		(name: CallName) =>
		(...args: unknown[]) =>
			new Promise<unknown>((resolve, reject) => {
				lastId += 1;
				waiting.set(lastId, { resolve, reject });
				const request: WorkerRequest = { id: lastId, call: name, args };
				worker ??= launch();
				worker.postMessage(request);
			});
	return {
		open: call("open"),
		select: call("select"),
		codecPrivate: call("codecPrivate"),
		initSegment: call("initSegment"),
		seek: call("seek"),
		next: call("next"),
		interrupt: call("interrupt"),
		get transfer() {
			return transfer;
		},
		close: () => worker?.terminate(),
	} as RemoteDemuxer;
}

/** Starts the worker. Nothing of it, the demuxer included, is downloaded
 * before this. */
export function startDemuxer(): RemoteDemuxer {
	return remoteDemuxer(
		() =>
			new Worker(new URL("./worker.ts", import.meta.url), { type: "module" }),
	);
}
