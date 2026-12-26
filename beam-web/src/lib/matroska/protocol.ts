/**
 * How the page talks to the demuxer in its worker: one call at a time, each
 * answered by its number.
 */
import {
	DemuxError,
	type MatroskaDescription,
	type MatroskaOutput,
} from "./demuxer";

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
	select(video: number, audio: number | null): void;
	initSegment(track: number): Uint8Array<ArrayBuffer>;
	seek(seconds: number): number;
	next(): MatroskaOutput;
}

type CallName = keyof MatroskaCalls;

export interface WorkerRequest {
	id: number;
	call: CallName;
	args: unknown[];
}

export type WorkerResponse = { id: number } & (
	| { result: unknown }
	| { error: { kind: DemuxError["kind"]; detail: string; status?: number } }
);

/** The demuxer from the page's side. */
export type RemoteDemuxer = {
	[Name in CallName]: (
		...args: Parameters<MatroskaCalls[Name]>
	) => Promise<ReturnType<MatroskaCalls[Name]>>;
} & {
	/** Stop at once, whatever it is doing. Calls under way never settle. */
	close(): void;
};

/** The part of a `Worker` this drives. */
export type WorkerLike = Pick<
	Worker,
	"postMessage" | "terminate" | "onmessage" | "onerror"
>;

/** Calls the demuxer in `worker`. */
export function remoteDemuxer(worker: WorkerLike): RemoteDemuxer {
	const waiting = new Map<
		number,
		{ resolve(value: unknown): void; reject(error: Error): void }
	>();
	let lastId = 0;

	worker.onmessage = ({ data }: MessageEvent<WorkerResponse>) => {
		const call = waiting.get(data.id);
		waiting.delete(data.id);
		if ("error" in data) {
			const { kind, detail, status } = data.error;
			call?.reject(new DemuxError(kind, detail, status));
		} else {
			call?.resolve(data.result);
		}
	};
	// The script itself did not load or run, which is a request like any other.
	worker.onerror = () => {
		for (const call of waiting.values()) {
			call.reject(new DemuxError("source", "the demuxer did not start"));
		}
		waiting.clear();
	};

	const call =
		(name: CallName) =>
		(...args: unknown[]) =>
			new Promise<unknown>((resolve, reject) => {
				lastId += 1;
				waiting.set(lastId, { resolve, reject });
				const request: WorkerRequest = { id: lastId, call: name, args };
				worker.postMessage(request);
			});
	return {
		open: call("open"),
		select: call("select"),
		initSegment: call("initSegment"),
		seek: call("seek"),
		next: call("next"),
		close: () => worker.terminate(),
	} as RemoteDemuxer;
}

/** Starts the worker. Nothing of it, the demuxer included, is downloaded
 * before this. */
export function startDemuxer(): RemoteDemuxer {
	return remoteDemuxer(
		new Worker(new URL("./worker.ts", import.meta.url), { type: "module" }),
	);
}
