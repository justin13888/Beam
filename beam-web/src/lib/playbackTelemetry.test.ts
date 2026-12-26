import { describe, expect, it, vi } from "vitest";
import {
	batchBody,
	browserFamily,
	MAX_EVENTS_PER_REQUEST,
	MAX_PENDING_EVENTS,
	MAX_REBUFFER_MS,
	type PlaybackEvent,
	rejectionFailureReason,
	type SendBatch,
	TelemetryQueue,
	TelemetryRecorder,
} from "./playbackTelemetry";

function start(fileId: string): PlaybackEvent {
	return { list: "starts", event: { file_id: fileId } };
}

function files(events: PlaybackEvent[]): (string | null)[] {
	return events.map((e) => ("file_id" in e.event ? e.event.file_id : null));
}

// The core's own queue and body cases (`telemetry.rs` in beam-client-core).
describe("TelemetryQueue", () => {
	it("never hands out more than a request takes, in order", () => {
		const queue = new TelemetryQueue();
		for (let i = 0; i < 120; i++) queue.record(start(`f${i}`));
		const first = queue.takeBatch();
		expect(first).toHaveLength(MAX_EVENTS_PER_REQUEST);
		expect(files(first)[0]).toBe("f0");
		expect(queue.takeBatch()).toHaveLength(MAX_EVENTS_PER_REQUEST);
		expect(queue.takeBatch()).toHaveLength(20);
		expect(queue.takeBatch()).toHaveLength(0);
	});

	it("puts a restored batch ahead of newer events", () => {
		const queue = new TelemetryQueue();
		queue.record(start("1"));
		queue.record(start("2"));
		const batch = queue.takeBatch();
		queue.record(start("3"));
		queue.restore(batch);
		expect(files(queue.takeBatch())).toEqual(["1", "2", "3"]);
	});

	it("drops the oldest when full, restored batches included", () => {
		const queue = new TelemetryQueue();
		queue.record(start("oldest"));
		for (let i = 0; i < MAX_PENDING_EVENTS; i++) queue.record(start("next"));
		expect(queue.size).toBe(MAX_PENDING_EVENTS);
		const batch = queue.takeBatch();
		expect(files(batch)[0]).toBe("next");
		for (let i = 0; i < batch.length; i++) queue.record(start("newer"));
		queue.restore(batch);
		expect(queue.size).toBe(MAX_PENDING_EVENTS);
	});

	it("lets go of everything and accepts nothing once disabled", () => {
		const queue = new TelemetryQueue();
		queue.record(start("1"));
		const batch = queue.takeBatch();
		queue.record(start("2"));
		queue.disable();
		queue.restore(batch);
		expect(queue.record(start("3"))).toBe(0);
		expect(queue.size).toBe(0);
	});
});

describe("batchBody", () => {
	it("omits the lists it has nothing for", () => {
		expect(batchBody("web_firefox", [start("1")])).toEqual({
			client_kind: "web_firefox",
			starts: [{ file_id: "1" }],
		});
	});
});

describe("browserFamily", () => {
	const webkit = "AppleWebKit/537.36 (KHTML, like Gecko)";
	it.each([
		[
			`Mozilla/5.0 (X11; Linux x86_64) ${webkit} Chrome/143.0 Safari/537.36`,
			"web_chromium",
		],
		[
			`Mozilla/5.0 (Windows NT 10.0) ${webkit} Chrome/143.0 Safari/537.36 Edg/143.0`,
			"web_chromium",
		],
		[
			"Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
			"web_firefox",
		],
		[
			`Mozilla/5.0 (Macintosh) ${webkit} Version/26.0 Safari/605.1.15`,
			"web_safari",
		],
		[
			`Mozilla/5.0 (iPhone) ${webkit} CriOS/143.0 Mobile/15E148 Safari/604.1`,
			"web_safari",
		],
		["Lynx/2.9", "web_other"],
	])("%s is %s", (userAgent, family) => {
		expect(browserFamily(userAgent)).toBe(family);
	});
});

describe("rejectionFailureReason", () => {
	it.each([
		["disc_structure", "container"],
		["transport_stream", "container"],
		["container_unsupported", "container"],
		["no_video_stream", "video_codec"],
		["video_codec_unsupported", "video_codec"],
		["audio_codec_unsupported", "audio_codec"],
	] as const)("counts %s as %s", (reason, counted) => {
		expect(rejectionFailureReason(reason)).toBe(counted);
	});
});

describe("TelemetryRecorder", () => {
	function recorder(...statuses: (number | null)[]) {
		const send = vi.fn<SendBatch>(async () =>
			statuses.length > 0 ? (statuses.shift() as number | null) : 204,
		);
		const queue = new TelemetryQueue();
		return {
			queue,
			send,
			recorder: new TelemetryRecorder(queue, "web_chromium", send),
		};
	}

	it("counts one start per file, and stalls only after it", async () => {
		const { recorder: r, send } = recorder();
		r.started(null);
		r.begin("f1");
		r.stalled(2_000);
		r.started(1);
		r.started(1);
		r.failed(true);
		r.stalled(1_500);
		await r.flush();
		expect(send.mock.calls.map(([body]) => body)).toEqual([
			{
				client_kind: "web_chromium",
				starts: [{ file_id: "f1", audio_track_index: 1 }],
				rebuffers: [{ file_id: "f1", duration_ms: 1_500 }],
			},
		]);
	});

	it.each([
		[true, "network"],
		[false, "other"],
	])(
		"counts one failure to start (network: %s) as %s",
		async (isNetwork, reason) => {
			const { recorder: r, send } = recorder();
			r.begin("f1");
			r.failed(isNetwork);
			r.failed(isNetwork);
			r.started(null);
			await r.flush();
			expect(send.mock.calls[0][0]).toEqual({
				client_kind: "web_chromium",
				start_failures: [{ file_id: "f1", reason, stage: "playback" }],
			});
		},
	);

	it("counts a later part's stalls against it, without a second start", async () => {
		const { recorder: r, send } = recorder();
		r.begin("cd1");
		r.started(null);
		r.partChanged("cd2");
		r.started(null);
		r.stalled(MAX_REBUFFER_MS + 1);
		r.stalled(0);
		await r.flush();
		expect(send.mock.calls[0][0]).toMatchObject({
			starts: [{ file_id: "cd1" }],
			rebuffers: [{ file_id: "cd2", duration_ms: MAX_REBUFFER_MS }],
		});
	});

	it("counts a switch, but not reloading the same file", async () => {
		const { recorder: r, send } = recorder();
		r.switched("a", "a", "manual");
		r.switched("a", "b", "auto");
		await r.flush();
		expect(send.mock.calls[0][0].source_switches).toEqual([
			{ from_file_id: "a", to_file_id: "b", trigger: "auto" },
		]);
	});

	it("sends a request's worth as soon as it waits", () => {
		const { recorder: r, send } = recorder();
		for (let i = 0; i < MAX_EVENTS_PER_REQUEST - 1; i++) {
			r.switched("a", "b", "manual");
		}
		expect(send).not.toHaveBeenCalled();
		r.switched("a", "b", "manual");
		expect(send).toHaveBeenCalledTimes(1);
	});

	it("stops for the session when the server says telemetry is off", async () => {
		const { recorder: r, send, queue } = recorder(409);
		r.switched("a", "b", "manual");
		await r.flush();
		r.switched("a", "b", "manual");
		await r.flush();
		expect(send).toHaveBeenCalledTimes(1);
		expect(queue.size).toBe(0);
	});

	it.each([
		["drops a refused batch", 422, 0],
		["keeps a batch the server could not take", 503, 1],
		["keeps a batch refused for its session", 401, 1],
		["keeps a batch that was never answered", null, 1],
	])("%s", async (_, status, left) => {
		const { recorder: r, queue } = recorder(status);
		r.switched("a", "b", "manual");
		await r.flush();
		expect(queue.size).toBe(left);
	});
});
