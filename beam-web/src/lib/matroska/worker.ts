/**
 * The demuxer's worker: reading a file waits on the network and repackaging it
 * takes time, and neither may hold up the page.
 */
import moduleUrl from "./beam_demux.wasm?url";
import { DemuxError, Demuxer } from "./demuxer";
import type { MatroskaFile, WorkerRequest, WorkerResponse } from "./protocol";
import { RangeReader, requestRangesOf } from "./rangeReader";

const scope = self as unknown as {
	onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null;
	postMessage(message: WorkerResponse, transfer: Transferable[]): void;
};

let demuxer: Demuxer | null = null;

async function open(file: MatroskaFile) {
	const response = await fetch(moduleUrl).catch((error) => {
		throw new DemuxError("source", `the demuxer did not load: ${error}`);
	});
	if (!response.ok) {
		throw new DemuxError("source", `the demuxer answered ${response.status}`);
	}
	const module = await WebAssembly.compile(await response.arrayBuffer());
	const reader = new RangeReader(
		file.sizeBytes,
		requestRangesOf(file.url),
		() => performance.now(),
	);
	demuxer = new Demuxer(module, (offset, length) =>
		reader.read(offset, length),
	);
	return demuxer.open(file.sizeBytes, file.durationSecs);
}

async function answer({ call, args }: WorkerRequest): Promise<unknown> {
	if (call === "open") return open(args[0] as MatroskaFile);
	if (!demuxer) throw new DemuxError("source", "no file is open");
	const method = demuxer[call] as (...args: unknown[]) => unknown;
	return method.apply(demuxer, args);
}

scope.onmessage = async ({ data }) => {
	try {
		const result = await answer(data);
		const bytes =
			result instanceof Uint8Array
				? result
				: (result as { bytes?: Uint8Array } | undefined)?.bytes;
		scope.postMessage(
			{ id: data.id, result },
			bytes ? [bytes.buffer as ArrayBuffer] : [],
		);
	} catch (error) {
		const { kind, message, status } =
			error instanceof DemuxError
				? error
				: new DemuxError("malformed", String(error));
		scope.postMessage(
			{ id: data.id, error: { kind, detail: message, status } },
			[],
		);
	}
};
