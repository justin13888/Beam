/**
 * The demuxer's worker: reading a file waits on the network and repackaging it
 * takes time, and neither may hold up the page.
 */
import audioModuleUrl from "./beam_audio.wasm?url";
import moduleUrl from "./beam_demux.wasm?url";
import { DemuxError, Demuxer, type MatroskaOutput } from "./demuxer";
import { inflate } from "./inflate";
import { loadModule } from "./loadModule";
import type {
	MatroskaCalls,
	MatroskaFile,
	WorkerRequest,
	WorkerResponse,
} from "./protocol";
import {
	RangeReader,
	requestRangesAheadOf,
	requestRangesOf,
} from "./rangeReader";
import { SoftwareAudio, type SoftwareCodec } from "./softwareAudio";

const scope = self as unknown as {
	onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null;
	postMessage(message: WorkerResponse, transfer: Transferable[]): void;
};

let demuxer: Demuxer | null = null;
let reader: RangeReader | null = null;

async function open(file: MatroskaFile) {
	const module = await loadModule(moduleUrl);
	const ranges = new RangeReader(
		file.sizeBytes,
		requestRangesOf(file.url),
		() => performance.now(),
		requestRangesAheadOf(file.url),
	);
	reader = ranges;
	demuxer = new Demuxer(module, (offset, length) =>
		ranges.read(offset, length),
	);
	return demuxer.open(file.sizeBytes, file.durationSecs);
}

let audioModule: WebAssembly.Module | null = null;

/** The decoder for a track, downloaded the first time one is needed. */
async function decoderFor(codec: SoftwareCodec): Promise<SoftwareAudio> {
	audioModule ??= await loadModule(audioModuleUrl);
	return new SoftwareAudio(audioModule, codec);
}

/** What is next, with a subtitle as it was before the file compressed it. One
 * that does not come out of that shows nothing. */
async function next(
	demuxer: Demuxer,
	reader: RangeReader,
): Promise<MatroskaOutput | null> {
	const output = await reader.step(() => demuxer.next());
	if (output === null) return null;
	if (output.type !== "caption" || !output.isDeflated) return output;
	const bytes = (await inflate(output.bytes)) ?? new Uint8Array();
	return { ...output, bytes, isDeflated: false };
}

async function answer({ call, args }: WorkerRequest): Promise<unknown> {
	if (call === "open") return open(args[0] as MatroskaFile);
	if (call === "interrupt") return reader?.interrupt();
	if (!demuxer || !reader) throw new DemuxError("source", "no file is open");
	if (call === "next") return next(demuxer, reader);
	if (call === "select") {
		const [video, audio, codec] = args as Parameters<MatroskaCalls["select"]>;
		const decoder = codec && (await decoderFor(codec));
		return demuxer.select(video, audio, decoder);
	}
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
			{ id: data.id, transfer: reader?.transfer, result },
			bytes ? [bytes.buffer as ArrayBuffer] : [],
		);
	} catch (error) {
		const { kind, message, status } =
			error instanceof DemuxError
				? error
				: new DemuxError("malformed", String(error));
		scope.postMessage(
			{
				id: data.id,
				transfer: reader?.transfer,
				error: { kind, detail: message, status },
			},
			[],
		);
	}
};
