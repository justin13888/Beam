import { beforeEach, describe, expect, it, vi } from "vitest";
import {
	AGREED_DISTANCE_SECS,
	RoomClock,
	type RoomPlayer,
	WatchParty,
	type WatchPlayback,
	type WatchRoom,
} from "./watchTogether";

const ME = "participant-me";
const HOST = "participant-host";

let nowMs = 0;

/** A player whose film moves only when a test says that time has passed. */
class Player implements RoomPlayer {
	secs = 0;
	lengthSecs: number | null = 600;
	paused = true;
	rate = 1;
	seeking = false;
	picture = true;
	plenty = true;
	buffered = false;
	/** Where it was sent, in order. */
	seeks: number[] = [];
	playError: Error | null = null;

	isOpen = () => true;
	positionSecs = () => this.secs;
	durationSecs = () => this.lengthSecs;
	isPaused = () => this.paused;
	isSeeking = () => this.seeking;
	hasEnded = () => this.secs === this.lengthSecs;
	hasPicture = () => this.picture;
	hasPlenty = () => this.plenty;
	isBuffered = () => this.buffered;
	play = async () => {
		if (this.playError) throw this.playError;
		this.paused = false;
	};
	pause = () => {
		this.paused = true;
	};
	goTo = (secs: number) => {
		this.seeks.push(secs);
		this.secs = secs;
	};
	setRate = (rate: number) => {
		this.rate = rate;
	};
}

function room(overrides: Partial<WatchRoom> = {}): WatchRoom {
	return {
		id: "room-1",
		title_id: "title-1",
		media_id: "title-1",
		revision: 1,
		settings: { controls: "everyone", on_stall: "wait" },
		is_playing: true,
		is_waiting: false,
		position_secs: 0,
		as_of_ms: 0,
		clock_ms: nowMs,
		participants: [HOST, ME].map((id) => ({
			id,
			name: id,
			is_host: id === HOST,
			is_connected: true,
			is_stalled: false,
		})),
		...overrides,
	};
}

/** This viewer in `initial`, with a server that a test answers for. */
function join(initial: WatchRoom) {
	const asked: WatchPlayback[] = [];
	const answers: {
		accept: (room: WatchRoom) => void;
		refuse: (error: Error) => void;
	}[] = [];
	const reports: boolean[] = [];
	const refusals: unknown[] = [];
	const party = new WatchParty(
		initial,
		ME,
		{
			setPlayback: (playback) => {
				asked.push(playback);
				return new Promise((accept, refuse) => {
					answers.push({ accept, refuse });
				});
			},
			reportStalled: (isStalled) => reports.push(isStalled),
			onRefused: (error) => refusals.push(error),
		},
		() => nowMs,
	);
	// The room's clock and this browser's are the same one here.
	party.clock.read(nowMs, nowMs, nowMs);
	const player = new Player();
	/** Lets time pass as the page does, half a second at a time. */
	const pass = (secs: number) => {
		for (let left = secs; left > 0; left -= 0.5) {
			nowMs += 500;
			if (!player.paused && player.picture) player.secs += 0.5 * player.rate;
			party.tick();
		}
	};
	return { party, player, asked, answers, reports, refusals, pass };
}

const settled = () => vi.waitFor(() => Promise.resolve());

beforeEach(() => {
	nowMs = 1_000_000;
});

describe("RoomClock", () => {
	it("trusts the quickest answer over a later one that queued behind the film", () => {
		const clock = new RoomClock();
		expect(clock.at(0)).toBeNull();
		clock.read(5_000, 100, 140);
		// Two seconds under way, nearly all of them on the way back.
		clock.read(6_010, 1_100, 3_100);
		expect(clock.at(3_120)).toBe(8_000);
	});

	it("keeps answering after a sleep until there is a reading to replace the old ones", () => {
		const clock = new RoomClock();
		clock.read(5_000, 0, 0);
		clock.startAgain();
		expect(clock.at(10)).toBe(5_010);
		clock.read(90_000, 20, 220);
		expect(clock.at(220)).toBe(90_100);
	});
});

describe("WatchParty, following the room", () => {
	it("goes to where the film is by now, not to where it was when the room was told", () => {
		const { party, player } = join(
			room({ position_secs: 60, as_of_ms: nowMs - 10_000 }),
		);
		party.attach(player);
		expect(player.paused).toBe(false);
		expect(player.secs).toBeCloseTo(70);
	});

	it("leaves a small distance alone, closes a larger one by speed, and seeks past the agreed one", () => {
		const { party, player, pass } = join(room({ as_of_ms: nowMs - 100_000 }));
		player.secs = 99.9;
		party.attach(player);
		expect([player.rate, player.seeks]).toEqual([1, []]);

		player.secs = 99.4;
		party.tick();
		expect(player.rate).toBeGreaterThan(1);
		pass(20);
		expect(player.rate).toBe(1);
		expect(Math.abs(party.positionSecs() - player.secs)).toBeLessThan(0.1);

		player.secs += 0.6;
		party.tick();
		expect(player.rate).toBeLessThan(1);
		expect(player.seeks).toEqual([]);

		player.secs = party.positionSecs() - AGREED_DISTANCE_SECS - 0.5;
		party.tick();
		expect(player.seeks).toEqual([party.positionSecs()]);
	});

	it("does as the room does when somebody pauses, seeks or plays", () => {
		const { party, player } = join(room({ as_of_ms: nowMs }));
		party.attach(player);
		party.receive(room({ revision: 2, is_playing: false, position_secs: 300 }));
		expect([player.paused, player.secs]).toEqual([true, 300]);
		// One that was overtaken on its way says nothing any more.
		party.receive(room({ revision: 1, position_secs: 5 }));
		expect([player.paused, player.secs]).toEqual([true, 300]);
		party.receive(room({ revision: 3, position_secs: 300, as_of_ms: nowMs }));
		expect(player.paused).toBe(false);
	});

	it("aims ahead by what its last seek took where the others carry on", () => {
		const settings = { controls: "everyone", on_stall: "carry_on" } as const;
		const { party, player, pass } = join(
			room({ settings, position_secs: 100, as_of_ms: nowMs }),
		);
		player.goTo = (secs) => {
			player.seeks.push(secs);
			player.secs = secs;
			player.picture = false;
		};
		party.attach(player);
		pass(2);
		expect(player.seeks).toEqual([100]);
		player.picture = true;
		party.tick();
		// It loaded for two seconds, and so is two behind.
		expect(player.seeks).toEqual([100, 104]);
		pass(2);
		player.picture = true;
		party.tick();
		expect(Math.abs(party.positionSecs() - player.secs)).toBeLessThanOrEqual(
			AGREED_DISTANCE_SECS,
		);
	});

	it("holds still for somebody without loading another place", () => {
		const { party, player } = join(room({ as_of_ms: nowMs - 50_000 }));
		player.secs = 50;
		party.attach(player);
		party.receive(room({ revision: 2, is_waiting: true, position_secs: 51.5 }));
		expect([player.paused, player.seeks]).toEqual([true, []]);
	});

	it("does not start a film again that has ended", () => {
		const { party, player, pass } = join(room({ as_of_ms: nowMs - 700_000 }));
		player.secs = 600;
		party.attach(player);
		pass(3);
		expect([player.paused, player.seeks]).toEqual([true, []]);
		// Until somebody goes back to an earlier moment.
		party.receive(room({ revision: 2, position_secs: 100, as_of_ms: nowMs }));
		pass(0.5);
		expect(player.paused).toBe(false);
		expect(Math.abs(party.positionSecs() - player.secs)).toBeLessThanOrEqual(
			AGREED_DISTANCE_SECS,
		);
	});
});

describe("WatchParty, taking what the viewer does to the room", () => {
	it("pauses for everyone where they paused, before the server has answered", async () => {
		const { party, player, asked, answers } = join(
			room({ as_of_ms: nowMs - 40_000 }),
		);
		player.secs = 40.1;
		party.attach(player);
		await settled();
		player.paused = true;
		party.paused();
		expect(asked).toEqual([{ is_playing: false, position_secs: 40.1 }]);
		// The room as it was, sent before the pause arrived.
		party.receive(room({ revision: 2, as_of_ms: nowMs - 40_000 }));
		expect(player.paused).toBe(true);

		answers[0].accept(
			room({ revision: 3, is_playing: false, position_secs: 40.1 }),
		);
		await settled();
		party.tick();
		expect([player.paused, player.seeks]).toEqual([true, []]);
	});

	it("sends only the last of several seeks made while one is under way", async () => {
		const { party, player, asked, answers } = join(room({ is_playing: false }));
		party.attach(player);
		for (const secs of [10, 20, 30]) {
			player.secs = secs;
			party.sought(secs);
		}
		expect(asked.map((a) => a.position_secs)).toEqual([10]);
		answers[0].accept(
			room({ revision: 2, is_playing: false, position_secs: 10 }),
		);
		await vi.waitFor(() => expect(asked).toHaveLength(2));
		expect(asked[1]).toEqual({ is_playing: false, position_secs: 30 });
		// The answer to the first does not take the viewer back.
		expect([player.secs, player.seeks]).toEqual([30, []]);
	});

	it("goes back to the room, and says so, when the server refuses", async () => {
		const { party, player, answers, refusals } = join(
			room({ is_playing: false, position_secs: 50 }),
		);
		player.secs = 50;
		party.attach(player);
		player.secs = 200;
		party.sought(200);
		const refusal = new Error("offline");
		answers[0].refuse(refusal);
		await vi.waitFor(() => expect(player.secs).toBe(50));
		expect(refusals).toEqual([refusal]);
	});

	it("takes what the player does by itself for nobody's wish", async () => {
		const { party, player, asked } = join(room({ as_of_ms: nowMs }));
		party.attach(player);
		// Its own play, a nudge over a gap, and a pause the room asked for.
		party.played();
		party.sought(player.secs + 0.3);
		party.receive(room({ revision: 2, is_playing: false }));
		party.paused();
		await settled();
		expect(asked).toEqual([]);
	});
});

describe("WatchParty, where only the host controls", () => {
	const settings = { controls: "host", on_stall: "wait" } as const;

	it("undoes a guest's seek, and lets them pause alone and catch up", async () => {
		const { party, player, asked, pass } = join(
			room({ settings, as_of_ms: nowMs - 100_000 }),
		);
		player.secs = 100;
		party.attach(player);
		await settled();
		player.secs = 400;
		party.sought(400);
		expect(player.secs).toBeCloseTo(100);

		player.paused = true;
		party.paused();
		expect(party.state().absence).toBe("paused");
		pass(30);
		expect(player.paused).toBe(true);

		player.paused = false;
		party.played();
		expect(party.state().absence).toBeNull();
		expect(player.secs).toBeCloseTo(130);
		party.seekTo(5);
		expect(asked).toEqual([]);
	});

	it("lets the guest control once they are the host", async () => {
		const { party, player, asked } = join(
			room({ settings, is_playing: false }),
		);
		party.attach(player);
		const participants = room().participants.filter(({ id }) => id === ME);
		participants[0].is_host = true;
		party.receive(
			room({ revision: 2, settings, is_playing: false, participants }),
		);
		player.paused = false;
		party.played();
		expect(asked).toEqual([{ is_playing: true, position_secs: 0 }]);
	});
});

describe("WatchParty, when a player cannot go on", () => {
	it("asks for a press where the browser will not play without one", async () => {
		const { party, player, asked, pass } = join(room({ as_of_ms: nowMs }));
		player.playError = new DOMException("", "NotAllowedError");
		party.attach(player);
		await vi.waitFor(() => expect(party.state().absence).toBe("blocked"));
		pass(5);
		player.playError = null;
		player.paused = false;
		party.played();
		expect(party.state().absence).toBeNull();
		expect(player.secs).toBeCloseTo(5);
		expect(asked).toEqual([]);
	});

	it("keeps following when a new source interrupts a play", async () => {
		const { party, player, pass } = join(room({ as_of_ms: nowMs }));
		player.playError = new DOMException("", "AbortError");
		party.attach(player);
		await settled();
		player.playError = null;
		pass(0.5);
		expect([party.state().absence, player.paused]).toEqual([null, false]);
	});

	it("reports a stall that lasts, and its end once there is enough to go on with", () => {
		const { party, player, reports, pass } = join(room({ as_of_ms: nowMs }));
		party.attach(player);
		pass(1);
		player.picture = false;
		player.plenty = false;
		pass(0.5);
		player.picture = true;
		pass(0.5);
		expect(reports).toEqual([]);

		player.picture = false;
		pass(2);
		expect(reports).toEqual([true]);
		// A picture, and nothing behind it.
		player.picture = true;
		pass(1);
		expect(reports).toEqual([true]);
		player.plenty = true;
		pass(0.5);
		expect(reports).toEqual([true, false]);
	});

	it.each([
		["held for somebody goes on", { is_waiting: true }, false],
		["paused for everyone stays so", { is_playing: false }, true],
	])("lets go of a player whose room has ended: one %s", (_, was, paused) => {
		const { party, player, pass } = join(room({ ...was, as_of_ms: nowMs }));
		party.attach(player);
		player.paused = true;
		player.rate = 1.05;
		party.end();
		expect(player.paused).toBe(paused);
		expect(player.rate).toBe(1);
		party.receive(room({ revision: 2, position_secs: 300 }));
		pass(5);
		expect(player.seeks).toEqual([]);
	});

	it("has nobody wait for a film that has yet to start, or one paused alone", () => {
		const { party, player, reports, pass } = join(
			room({
				settings: { controls: "host", on_stall: "wait" },
				as_of_ms: nowMs,
			}),
		);
		player.picture = false;
		player.plenty = false;
		party.attach(player);
		pass(10);
		expect(reports).toEqual([]);

		player.picture = true;
		pass(2);
		player.paused = true;
		party.paused();
		player.picture = false;
		pass(10);
		expect(reports).toEqual([]);
	});
});
