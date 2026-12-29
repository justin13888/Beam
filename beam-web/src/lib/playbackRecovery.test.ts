import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StreamProbe } from "./playbackFailure";
import {
	ASK_SERVER_AFTER_MS,
	GIVE_UP_MS,
	PlaybackRecovery,
	Recovery,
	type RecoveryHost,
	readFailureForStatus,
	stallCause,
} from "./playbackRecovery";

// The core's own cases: `capability/recovery.rs` in beam-client-core.

const retry = (afterMs: number, isVisible: boolean) => ({
	kind: "retry",
	afterMs,
	isVisible,
});
const STOP = { kind: "stop" };

describe("Recovery", () => {
	it("waits longer each time, and says so only once the film runs out", () => {
		const recovery = new Recovery();
		for (const [now, buffered, step] of [
			[0, 20_000, retry(1_000, false)],
			[1_000, 19_000, retry(2_000, false)],
			[3_000, 17_000, retry(4_000, false)],
			[7_000, 500, retry(8_000, false)],
			[15_000, 499, retry(8_000, true)],
			[74_999, 0, retry(8_000, true)],
			[75_000, 0, STOP],
		] as const) {
			expect(recovery.readFailed(now, buffered, "no_answer")).toEqual(step);
		}
	});

	it("never asks again for what was refused or is not there", () => {
		for (const failure of ["refused", "missing"] as const) {
			expect(new Recovery().readFailed(0, 60_000, failure)).toEqual(STOP);
		}
	});

	it("begins again after it recovered, and once the network is back", () => {
		const recovery = new Recovery();
		expect(recovery.networkReturned()).toBe(false);
		recovery.readFailed(0, 0, "server_error");
		recovery.readFailed(1_000, 0, "server_error");
		expect(recovery.networkReturned()).toBe(true);
		expect(recovery.readFailed(2_000, 0, "no_answer")).toEqual(
			retry(1_000, true),
		);
		// A network that comes and goes is still the same wait.
		expect(recovery.readFailed(GIVE_UP_MS, 0, "no_answer")).toEqual(STOP);

		recovery.readFailed(0, 0, "no_answer");
		recovery.recovered();
		expect(recovery.readFailed(GIVE_UP_MS, 0, "no_answer")).toEqual(
			retry(1_000, true),
		);
	});
});

it.each([
	[401, "refused"],
	[403, "refused"],
	[404, "missing"],
	[416, "missing"],
	[408, "server_error"],
	[429, "server_error"],
	[500, "server_error"],
	[503, "server_error"],
])("takes a %s for %s", (status, failure) => {
	expect(readFailureForStatus(status)).toBe(failure);
});

it.each([
	[0, true, "slow_link"],
	[0, null, "slow_link"],
	[0, false, "outage"],
	[5_999, false, "outage"],
	[6_000, false, "decoder"],
	[6_000, true, "decoder"],
] as const)(
	"blames a stall with %s ms ahead, reachable: %s, on %s",
	(bufferedMs, isReachable, cause) => {
		expect(stallCause(bufferedMs, isReachable)).toBe(cause);
	},
);

describe("PlaybackRecovery", () => {
	const answer = (status: StreamProbe["status"]): StreamProbe => ({
		status,
		sessionHonoured: status !== 401,
	});
	let bufferedMs: number;
	let status: StreamProbe["status"];
	let willPlay: boolean;
	let isHeld: boolean;
	const heard = {
		ask: vi.fn(async () => answer(status)),
		onReconnecting: vi.fn<RecoveryHost["onReconnecting"]>(),
		reload: vi.fn(() => willPlay),
		isHeld: () => isHeld,
		stop: vi.fn<RecoveryHost["stop"]>(),
	};
	let recovery: PlaybackRecovery;
	const elapse = (ms: number) => vi.advanceTimersByTimeAsync(ms);

	beforeEach(() => {
		vi.useFakeTimers();
		vi.clearAllMocks();
		bufferedMs = 0;
		status = "unreachable";
		willPlay = true;
		isHeld = false;
		recovery = new PlaybackRecovery({
			nowMs: () => Date.now(),
			bufferedMs: () => bufferedMs,
			...heard,
		});
	});
	afterEach(() => {
		recovery.recovered();
		vi.useRealTimers();
	});

	it("loads a failed element again only once the server answers", async () => {
		expect(recovery.failed("network")).toBe(true);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(true);
		await elapse(3_000);
		expect(heard.ask).toHaveBeenCalledTimes(2);
		expect(heard.reload).not.toHaveBeenCalled();

		status = 206;
		await elapse(4_000);
		expect(heard.reload).toHaveBeenCalledTimes(1);
		expect(recovery.isStruggling).toBe(true);
		recovery.recovered();
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(false);
		expect(recovery.isStruggling).toBe(false);
	});

	it("gives up after a minute, and says why", async () => {
		recovery.failed("network");
		await elapse(GIVE_UP_MS - 1);
		expect(heard.stop).not.toHaveBeenCalled();
		await elapse(9_000);
		expect(heard.stop.mock.calls).toMatchObject([[{ kind: "network" }]]);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(false);

		await elapse(GIVE_UP_MS);
		expect(heard.stop).toHaveBeenCalledTimes(1);
	});

	it("tells a server that is down from one that is out of reach", async () => {
		status = 503;
		recovery.failed("server");
		await elapse(GIVE_UP_MS + 9_000);
		expect(heard.stop.mock.calls).toMatchObject([[{ kind: "server" }]]);
	});

	it.each([
		[401, "session"],
		[403, "missing"],
		[404, "missing"],
		[409, "stopped"],
	] as const)("stops at once when the server says %s", async (says, kind) => {
		recovery.failed("network");
		status = says;
		await elapse(1_000);
		expect(heard.stop.mock.calls).toMatchObject([[{ kind }]]);
		await elapse(GIVE_UP_MS);
		expect(heard.ask).toHaveBeenCalledTimes(1);
	});

	it("does not take on what asking again cannot change", () => {
		for (const kind of ["session", "missing", "unsupported"] as const) {
			expect(recovery.failed(kind)).toBe(false);
		}
		expect(heard.onReconnecting).not.toHaveBeenCalled();
	});

	it("tries at once when the network is back, and not before it was lost", async () => {
		recovery.networkReturned();
		await elapse(0);
		expect(heard.ask).not.toHaveBeenCalled();

		recovery.failed("network");
		await elapse(7_000);
		heard.ask.mockClear();
		status = 200;
		recovery.networkReturned();
		await elapse(0);
		expect(heard.ask).toHaveBeenCalledTimes(1);
		expect(heard.reload).toHaveBeenCalledTimes(1);
	});

	it("asks the server about a wait that nothing explains", async () => {
		recovery.waitStarted(true);
		await elapse(ASK_SERVER_AFTER_MS - 1);
		expect(heard.ask).not.toHaveBeenCalled();
		await elapse(1);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(true);

		status = 200;
		await elapse(1_000);
		expect(heard.reload).toHaveBeenCalledTimes(1);
		expect(recovery.stallEnded(true)).toBe("outage");
	});

	it("leaves a slow link to itself, and the element with it", async () => {
		status = 200;
		recovery.waitStarted(true);
		await elapse(20_000);
		expect(heard.reload).not.toHaveBeenCalled();
		expect(heard.onReconnecting).not.toHaveBeenCalledWith(true);
		expect(await recovery.causeOfStalls()).toBe("slow_link");
		expect(recovery.stallEnded(true)).toBe("slow_link");
	});

	it("knows a slow device by the film it has and does not show", async () => {
		bufferedMs = 20_000;
		recovery.waitStarted(true);
		expect(await recovery.causeOfStalls()).toBe("decoder");
		expect(heard.ask).not.toHaveBeenCalled();
		recovery.networkReturned();
		await elapse(0);
		expect(heard.reload).not.toHaveBeenCalled();
		expect(recovery.stallEnded(true)).toBe("decoder");
	});

	it("ignores an answer that comes after playback went on", async () => {
		let answerNow = (_: StreamProbe) => {};
		recovery.waitStarted(true);
		heard.ask.mockReturnValueOnce(
			new Promise((resolve) => {
				answerNow = resolve;
			}),
		);
		await elapse(ASK_SERVER_AFTER_MS);
		recovery.stallEnded(true);
		answerNow(answer("unreachable"));
		await elapse(GIVE_UP_MS);
		expect(heard.onReconnecting).not.toHaveBeenCalledWith(true);
		expect(heard.reload).not.toHaveBeenCalled();
	});

	it("is over once a film nobody is watching has been loaded again", async () => {
		willPlay = false;
		status = 200;
		recovery.failed("network");
		await elapse(1_000);
		expect(heard.reload).toHaveBeenCalledTimes(1);
		expect(recovery.isStruggling).toBe(false);
		await elapse(GIVE_UP_MS);
		expect(heard.ask).toHaveBeenCalledTimes(1);
	});

	it("looks after the wait that a seek begins, without calling it a stall", async () => {
		recovery.waitStarted(false);
		expect(recovery.isStruggling).toBe(false);
		status = 200;
		recovery.networkReturned();
		await elapse(0);
		expect(heard.reload).toHaveBeenCalledTimes(1);
	});

	it("goes on through a pause, and through whatever is waited for next", async () => {
		recovery.waitStarted(false);
		recovery.failed("network");
		recovery.waitEnded(false);
		expect(recovery.isRecovering).toBe(true);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(true);

		status = 200;
		recovery.waitStarted(false);
		await elapse(1_000);
		expect(heard.reload).toHaveBeenCalledTimes(1);
		recovery.waitEnded(true);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(false);
	});

	it.each([
		["goes on where the player is held for somebody", true],
		["is over where the viewer pauses", false],
	])("%s once the film is loaded again", async (_, held) => {
		status = 200;
		recovery.failed("network");
		await elapse(1_000);
		recovery.waitStarted(false);
		isHeld = held;
		recovery.waitEnded(false);
		expect(recovery.isRecovering).toBe(held);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(held);
	});

	it("asks nothing more of a wait the viewer paused, with nothing to load again", async () => {
		recovery.waitStarted(false);
		recovery.waitEnded(false);
		await elapse(GIVE_UP_MS);
		expect(heard.ask).not.toHaveBeenCalled();
	});

	it("says no more of reads behind the element once they go through", () => {
		recovery.readFailedBehind(true);
		recovery.readsGoOnBehind();
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(false);

		recovery.waitStarted(false);
		recovery.readFailedBehind(true);
		recovery.readsGoOnBehind();
		// There is no picture yet.
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(true);
		recovery.recovered();
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(false);
	});

	it("speaks of a read the demuxer is trying again only when it shows", () => {
		recovery.readFailedBehind(false);
		expect(heard.onReconnecting).not.toHaveBeenCalled();
		recovery.waitStarted(true);
		recovery.readFailedBehind(true);
		expect(heard.onReconnecting).toHaveBeenLastCalledWith(true);
		expect(recovery.retries).toBe(2);
		expect(recovery.stallEnded(true)).toBe("outage");
	});
});
