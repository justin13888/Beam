import { describe, expect, it } from "vitest";
import { remoteDemuxer, type WorkerLike, type WorkerRequest } from "./protocol";

function setUp() {
	const asked: WorkerRequest[] = [];
	const worker: WorkerLike = {
		onmessage: null,
		onerror: null,
		postMessage: (request: WorkerRequest) => void asked.push(request),
		terminate: () => {},
	};
	const reply = (data: unknown) =>
		worker.onmessage?.call(
			worker as Worker,
			new MessageEvent("message", { data }),
		);
	return { asked, worker, reply, demuxer: remoteDemuxer(worker) };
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

	it("fails the calls waiting on a worker that did not start", async () => {
		const { worker, demuxer } = setUp();
		const next = demuxer.next();
		worker.onerror?.call(worker as Worker, new ErrorEvent("error"));
		await expect(next).rejects.toMatchObject({ kind: "source" });
	});
});
