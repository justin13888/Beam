import { describe, expect, it } from "vitest";
import { remoteDemuxer, type WorkerLike, type WorkerRequest } from "./protocol";

function setUp() {
	const asked: WorkerRequest[] = [];
	const workers: WorkerLike[] = [];
	const demuxer = remoteDemuxer(() => {
		const worker: WorkerLike = {
			onmessage: null,
			onerror: null,
			postMessage: (request: WorkerRequest) => void asked.push(request),
			terminate: () => {},
		};
		workers.push(worker);
		return worker;
	});
	const latest = () => workers.at(-1) as Worker;
	const reply = (data: unknown) =>
		latest().onmessage?.(new MessageEvent("message", { data }));
	const fail = () => latest().onerror?.(new ErrorEvent("error"));
	return { asked, workers, reply, fail, demuxer };
}

describe("remoteDemuxer", () => {
	it("matches each answer to its call, in whatever order they come", async () => {
		const { asked, reply, demuxer } = setUp();
		const seek = demuxer.seek(12);
		const next = demuxer.next();
		expect(asked.map(({ call, args }) => [call, args])).toEqual([
			["seek", [12]],
			["next", []],
		]);
		reply({ id: asked[1].id, result: { type: "end" } });
		reply({ id: asked[0].id, result: 10 });
		expect(await seek).toBe(10);
		expect(await next).toEqual({ type: "end" });
	});

	it("carries a failure across with what decides whether to try again", async () => {
		const { asked, reply, demuxer } = setUp();
		const seek = demuxer.seek(12);
		const error = { kind: "source", detail: "no", status: 404 };
		reply({ id: asked[0].id, error });
		await expect(seek).rejects.toMatchObject({
			name: "DemuxError",
			kind: "source",
			status: 404,
		});
	});

	it("knows how the file is arriving from whichever answer came last", async () => {
		const { asked, reply, demuxer } = setUp();
		expect(demuxer.transfer).toBeNull();
		const seek = demuxer.seek(12);
		const transfer = { bitsPerSecond: 8_000_000 };
		reply({ id: asked[0].id, transfer, result: 10 });
		await seek;
		expect(demuxer.transfer).toEqual(transfer);
	});

	const file = { url: "/film", sizeBytes: 1, durationSecs: null };

	it("tries again in a new worker after one that did not start", async () => {
		const { asked, workers, reply, fail, demuxer } = setUp();
		const first = demuxer.open(file);
		fail();
		await expect(first).rejects.toMatchObject({ kind: "source" });

		const second = demuxer.open(file);
		expect(workers).toHaveLength(2);
		reply({ id: asked[1].id, result: { duration: 5, tracks: [] } });
		expect(await second).toEqual({ duration: 5, tracks: [] });
	});

	it("replaces a worker that failed before anything was asked of it", async () => {
		const { asked, workers, reply, fail, demuxer } = setUp();
		fail();
		const opened = demuxer.open(file);
		expect(workers).toHaveLength(2);
		reply({ id: asked[0].id, result: { duration: 5, tracks: [] } });
		expect(await opened).toEqual({ duration: 5, tracks: [] });
	});
});
