import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
	type PlaybackListener,
	type PlaybackStart,
	PlayerController,
} from "./playerController";

// The element's events are played by hand, in the order a browser and Vidstack
// raise them, over the `{currentTime, duration}` pair the controller reads.

let now: number;
let player: { currentTime: number; duration: number };
let controller: PlayerController;
let heard: ReturnType<typeof listener>;

function listener() {
	return {
		onPosition: vi.fn<Required<PlaybackListener>["onPosition"]>(),
		onEnded: vi.fn<Required<PlaybackListener>["onEnded"]>(),
		onStarted: vi.fn<Required<PlaybackListener>["onStarted"]>(),
		onWaitStarted: vi.fn<Required<PlaybackListener>["onWaitStarted"]>(),
		onWaitEnded: vi.fn<Required<PlaybackListener>["onWaitEnded"]>(),
		onStall: vi.fn<Required<PlaybackListener>["onStall"]>(),
		onSustainedStall: vi.fn<Required<PlaybackListener>["onSustainedStall"]>(),
		onPlayingChange: vi.fn<Required<PlaybackListener>["onPlayingChange"]>(),
		onPaused: vi.fn<Required<PlaybackListener>["onPaused"]>(),
	};
}

beforeEach(() => {
	vi.useFakeTimers();
	now = 0;
	player = { currentTime: 0, duration: 1_000 };
	heard = listener();
	controller = new PlayerController(
		() => player,
		() => heard,
		() => now,
	);
});

afterEach(() => {
	controller.stop();
	vi.useRealTimers();
});

function start(overrides: Partial<PlaybackStart> = {}): PlaybackStart {
	return { src: "a", startKey: 1, startTime: 0, ...overrides };
}

function elapse(ms: number) {
	now += ms;
	vi.advanceTimersByTime(ms);
}

/** Time moves on, as it does while the picture does. */
function advance(secs: number) {
	elapse(secs * 1_000);
	player.currentTime += secs;
	controller.timeUpdate();
}

function seek(to: number) {
	player.currentTime = to;
	controller.seeking();
	controller.timeUpdate();
	controller.seeked();
}

/** Loaded, playing, and a little way in. */
function playing(overrides: Partial<PlaybackStart> = {}) {
	controller.load(start(overrides));
	controller.canPlay();
	controller.play();
	controller.playing();
	advance(1);
	heard.onPosition.mockClear();
	heard.onWaitStarted.mockClear();
	heard.onWaitEnded.mockClear();
}

describe("where a source starts", () => {
	it("seeks to the resume point once the source can play", () => {
		controller.load(start({ startTime: 42 }));
		expect(player.currentTime).toBe(0);
		controller.canPlay();
		expect(player.currentTime).toBe(42);
	});

	it("seeks when the resume point arrives after the source is ready", () => {
		controller.load(start({ startTime: null }));
		controller.canPlay();
		controller.playing();
		player.currentTime = 3;
		controller.load(start({ startTime: 42 }));
		expect(player.currentTime).toBe(42);
	});

	it("does not send a viewer who has already sought to a late resume point", () => {
		controller.load(start({ startTime: null }));
		controller.canPlay();
		seek(300);
		controller.load(start({ startTime: 42 }));
		expect(player.currentTime).toBe(300);
	});

	it("does not seek a source that starts at its beginning", () => {
		controller.load(start({ startTime: null }));
		controller.canPlay();
		controller.playing();
		player.currentTime = 3;
		controller.load(start({ startTime: 0 }));
		expect(player.currentTime).toBe(3);
	});

	it("restarts the same source from its beginning when asked again", () => {
		playing({ startTime: 42 });
		controller.load(start({ startKey: 2, startTime: 0 }));
		expect(player.currentTime).toBe(0);
	});

	it("takes a corrected resume point only until playback begins", () => {
		controller.load(start({ startTime: 42 }));
		controller.canPlay();
		controller.seeking();
		controller.seeked();
		controller.load(start({ startTime: 60 }));
		expect(player.currentTime).toBe(60);

		controller.seeking();
		controller.seeked();
		controller.playing();
		controller.load(start({ startTime: 90 }));
		expect(player.currentTime).toBe(60);
	});

	it("applies the next source's start to the next source", () => {
		playing();
		controller.load(start({ src: "b", startKey: 2, startTime: 7 }));
		expect(player.currentTime).not.toBe(7);
		player.currentTime = 0;
		controller.canPlay();
		expect(player.currentTime).toBe(7);
	});
});

describe("which positions are the viewer's", () => {
	it("offers nothing for a page that was only opened", () => {
		controller.load(start({ startTime: 42 }));
		controller.canPlay();
		controller.seeking();
		controller.timeUpdate();
		controller.seeked();
		controller.pause();
		expect(heard.onPosition).not.toHaveBeenCalled();
	});

	it("offers nothing while the resume point is still being asked", () => {
		controller.load(start({ startTime: null }));
		controller.canPlay();
		controller.playing();
		advance(5);
		expect(heard.onPosition).not.toHaveBeenCalled();
	});

	it("offers each position played, with the duration where it is known", () => {
		playing();
		advance(1);
		expect(heard.onPosition).toHaveBeenLastCalledWith(2, 1_000, false);
		player.duration = Number.NaN;
		advance(1);
		expect(heard.onPosition).toHaveBeenLastCalledWith(3, null, false);
	});

	it("marks a pause and a seek as worth reporting at once", () => {
		playing();
		controller.pause();
		expect(heard.onPosition).toHaveBeenLastCalledWith(1, 1_000, true);
		seek(500);
		expect(heard.onPosition).toHaveBeenLastCalledWith(500, 1_000, true);
	});

	it("leaves the pause at the end to the end", () => {
		playing();
		player.currentTime = 999.8;
		controller.pause();
		controller.ended();
		expect(heard.onPosition).not.toHaveBeenCalled();
		expect(heard.onEnded).toHaveBeenCalledExactlyOnceWith(1_000);
	});

	it("offers nothing of the old source once the next is loading", () => {
		playing();
		controller.load(start({ src: "b", startKey: 2 }));
		controller.timeUpdate();
		controller.pause();
		expect(heard.onPosition).not.toHaveBeenCalled();
	});

	it("tells of each source's start once", () => {
		playing();
		controller.pause();
		controller.play();
		controller.playing();
		expect(heard.onStarted).toHaveBeenCalledTimes(1);
		playing({ src: "b", startKey: 2 });
		expect(heard.onStarted).toHaveBeenCalledTimes(2);
	});

	it("tells of a restart of the same source once it plays on, though nothing says playing", () => {
		playing({ startTime: 42 });
		controller.load(start({ startKey: 2, startTime: 0 }));
		controller.seeking();
		controller.seeked();
		controller.timeUpdate();
		expect(heard.onStarted).toHaveBeenCalledTimes(1);
		advance(1);
		advance(1);
		expect(heard.onStarted).toHaveBeenCalledTimes(2);
	});

	it("does not tell of a restart while paused until it is played", () => {
		playing({ startTime: 42 });
		controller.pause();
		controller.load(start({ startKey: 2, startTime: 0 }));
		controller.seeking();
		controller.seeked();
		controller.timeUpdate();
		expect(heard.onStarted).toHaveBeenCalledTimes(1);
		controller.play();
		controller.playing();
		expect(heard.onStarted).toHaveBeenCalledTimes(2);
	});

	it("tells of a replay after the end", () => {
		playing();
		controller.ended();
		seek(0);
		expect(heard.onStarted).toHaveBeenCalledTimes(1);
		controller.play();
		controller.playing();
		expect(heard.onStarted).toHaveBeenCalledTimes(2);
	});
});

describe("whether it is playing", () => {
	it("stops with the source that was playing, and starts with the next", () => {
		playing();
		controller.load(start({ src: "b", startKey: 2 }));
		expect(heard.onPlayingChange.mock.calls).toEqual([[true], [false]]);
		controller.canPlay();
		controller.play();
		expect(heard.onPlayingChange).toHaveBeenLastCalledWith(true);
		expect(heard.onPlayingChange).toHaveBeenCalledTimes(3);
	});

	it("goes on when the same source is put somewhere else", () => {
		playing();
		controller.load(start({ startKey: 2, startTime: 500 }));
		expect(heard.onPlayingChange).toHaveBeenCalledExactlyOnceWith(true);
	});

	it("tells the viewer's pause, picture or not, from every other stop", () => {
		playing();
		controller.load(start({ src: "b", startKey: 2 }));
		controller.canPlay();
		controller.play();
		player.currentTime = player.duration;
		controller.pause();
		controller.ended();
		expect(heard.onPaused).not.toHaveBeenCalled();

		player.currentTime = 0;
		controller.load(start({ src: "c", startKey: 3 }));
		controller.canPlay();
		controller.play();
		controller.pause();
		expect(heard.onPaused).toHaveBeenCalledOnce();
	});
});

describe("what a stall is", () => {
	it("measures a mid-play stall until playback goes on", () => {
		playing();
		controller.waiting();
		elapse(1_500);
		controller.playing();
		expect(heard.onStall).toHaveBeenCalledExactlyOnceWith(1_500, true);
	});

	it("is not over because the stalled time is reported again", () => {
		playing();
		controller.waiting();
		elapse(16);
		controller.timeUpdate();
		elapse(1_484);
		controller.playing();
		expect(heard.onStall).toHaveBeenCalledExactlyOnceWith(1_500, true);
	});

	it("is over once time moves on, though nothing says playing", () => {
		playing();
		controller.waiting();
		advance(1);
		expect(heard.onStall).toHaveBeenCalledExactlyOnceWith(1_000, true);
	});

	it("does not count the buffering of a start", () => {
		controller.load(start());
		controller.play();
		controller.waiting();
		elapse(20_000);
		controller.canPlay();
		controller.playing();
		expect(heard.onStall).not.toHaveBeenCalled();
		expect(heard.onSustainedStall).not.toHaveBeenCalled();
	});

	it("does not count the buffering of a seek, but does the stall after it", () => {
		playing();
		player.currentTime = 500;
		controller.seeking();
		controller.timeUpdate();
		controller.waiting();
		elapse(20_000);
		controller.seeked();
		controller.timeUpdate();
		controller.waiting();
		elapse(1_000);
		expect(heard.onStall).not.toHaveBeenCalled();
		expect(heard.onSustainedStall).not.toHaveBeenCalled();

		advance(1);
		controller.waiting();
		elapse(700);
		controller.playing();
		expect(heard.onStall).toHaveBeenCalledExactlyOnceWith(700, true);
	});

	it("does not count waiting while paused, and stops counting at a pause", () => {
		playing();
		controller.pause();
		controller.waiting();
		elapse(20_000);
		controller.play();
		controller.playing();
		expect(heard.onStall).not.toHaveBeenCalled();

		controller.waiting();
		elapse(400);
		controller.pause();
		elapse(20_000);
		expect(heard.onStall).toHaveBeenCalledExactlyOnceWith(400, false);
		expect(heard.onSustainedStall).not.toHaveBeenCalled();
	});

	it("tells once per source when stalls keep coming", () => {
		playing();
		for (let i = 0; i < 5; i++) {
			controller.waiting();
			elapse(500);
			controller.playing();
			advance(2);
		}
		expect(heard.onSustainedStall).toHaveBeenCalledTimes(1);
	});

	it("tells of one stall that never ends", () => {
		playing();
		controller.waiting();
		elapse(14_000);
		expect(heard.onSustainedStall).not.toHaveBeenCalled();
		elapse(2_000);
		expect(heard.onSustainedStall).toHaveBeenCalledTimes(1);
	});

	it("tells of the wait after a seek apart from a stall", () => {
		playing();
		controller.waiting();
		expect(heard.onWaitStarted.mock.calls).toEqual([[true]]);
		controller.playing();
		// The end of a stall is told as that.
		expect(heard.onWaitEnded).not.toHaveBeenCalled();
		advance(1);

		player.currentTime = 500;
		controller.seeking();
		controller.waiting();
		controller.seeked();
		expect(heard.onWaitStarted.mock.calls).toEqual([[true], [false]]);
		expect(heard.onWaitEnded).not.toHaveBeenCalled();
		controller.playing();
		expect(heard.onWaitEnded).toHaveBeenCalledTimes(1);
		expect(heard.onStall).toHaveBeenCalledTimes(1);
	});

	it("waits for the picture where it is put somewhere else in a stall", () => {
		playing();
		controller.waiting();
		controller.load(start({ startKey: 2, startTime: 500 }));
		controller.seeking();
		expect(heard.onStall).toHaveBeenCalledExactlyOnceWith(0, false);
		expect(heard.onWaitStarted.mock.calls).toEqual([[true], [false]]);
		controller.seeked();
		expect(heard.onWaitEnded).not.toHaveBeenCalled();
		controller.playing();
		expect(heard.onWaitEnded).toHaveBeenCalledExactlyOnceWith(true);
	});

	it("waits for the first picture from when it is asked for", () => {
		controller.load(start());
		expect(heard.onWaitStarted).not.toHaveBeenCalled();
		controller.play();
		controller.waiting();
		expect(heard.onWaitStarted.mock.calls).toEqual([[false]]);
		controller.playing();
		expect(heard.onWaitEnded).toHaveBeenCalledTimes(1);
	});

	it("waits for a seek's picture only while it is to play", () => {
		playing();
		controller.seeking();
		controller.pause();
		expect(heard.onWaitEnded).toHaveBeenLastCalledWith(false);
		seek(300);
		expect(heard.onWaitStarted).toHaveBeenCalledTimes(1);

		controller.play();
		expect(heard.onWaitStarted.mock.calls).toEqual([[false], [false]]);
		controller.playing();
		expect(heard.onWaitEnded).toHaveBeenLastCalledWith(true);
		expect(heard.onWaitEnded).toHaveBeenCalledTimes(2);
	});

	it("does not count a stall its listener excuses", () => {
		playing();
		heard.onStall.mockReturnValue(false);
		for (let i = 0; i < 4; i++) {
			controller.waiting();
			elapse(500);
			controller.playing();
			advance(1);
		}
		expect(heard.onSustainedStall).not.toHaveBeenCalled();
	});

	it("excuses a stall once, though its verdict and its end both do", () => {
		playing();
		const stall = () => {
			controller.waiting();
			elapse(500);
			controller.playing();
			advance(1);
		};
		stall();
		stall();
		heard.onSustainedStall.mockImplementationOnce((excuse) => excuse());
		heard.onStall.mockReturnValueOnce(false);
		stall();
		expect(heard.onSustainedStall).toHaveBeenCalledTimes(1);
		// The two before it still count.
		stall();
		expect(heard.onSustainedStall).toHaveBeenCalledTimes(2);
	});

	it("tells again of stalls after the first telling was excused", () => {
		heard.onSustainedStall.mockImplementationOnce((excuse) => excuse());
		playing();
		controller.waiting();
		elapse(16_000);
		expect(heard.onSustainedStall).toHaveBeenCalledTimes(1);
		controller.playing();
		advance(1);
		controller.waiting();
		elapse(16_000);
		expect(heard.onSustainedStall).toHaveBeenCalledTimes(2);
	});

	it("forgets the last source's stalls", () => {
		playing();
		for (let i = 0; i < 2; i++) {
			controller.waiting();
			elapse(500);
			controller.playing();
			advance(1);
		}
		playing({ src: "b", startKey: 2 });
		controller.waiting();
		elapse(500);
		controller.playing();
		expect(heard.onSustainedStall).not.toHaveBeenCalled();
	});
});
