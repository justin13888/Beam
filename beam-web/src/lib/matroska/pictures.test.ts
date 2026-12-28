import { describe, expect, it } from "vitest";
import { type Picture, pictureTrack } from "./pictures";

const u16 = (value: number) => [value >> 8, value & 255];
const u24 = (value: number) => [value >> 16, ...u16(value & 0xffff)];
const segment = (kind: number, body: number[]) => [
	kind,
	...u16(body.length),
	...body,
];

const EPOCH = 0x80;
const NORMAL = 0;

interface Placed {
	id: number;
	x: number;
	y: number;
	crop?: [number, number, number, number];
}

function composition(state: number, objects: Placed[], palette = 0) {
	return segment(0x16, [
		...u16(1920),
		...u16(1080),
		0x10,
		...u16(0),
		state,
		0,
		palette,
		objects.length,
		...objects.flatMap(({ id, x, y, crop }) => [
			...u16(id),
			0,
			crop ? 0x80 : 0,
			...u16(x),
			...u16(y),
			...(crop?.flatMap(u16) ?? []),
		]),
	]);
}

/** Entry 1 is white, 2 is black and half as strong. */
const PALETTE = segment(0x14, [
	...[0, 0],
	...[1, 235, 128, 128, 255],
	...[2, 16, 128, 128, 128],
]);

function object(id: number, width: number, height: number, runs: number[]) {
	const size = [...u24(runs.length + 4), ...u16(width), ...u16(height)];
	return segment(0x15, [...u16(id), 0, 0xc0, ...size, ...runs]);
}

const END = segment(0x80, []);

/** Two lines: one white and two black, then three white. */
const RUNS = [1, 0, 0x82, 2, 0, 0, 0, 0x83, 1, 0, 0];

const packet = (start: number, ...segments: number[][]) => ({
	start,
	end: null,
	bytes: new Uint8Array(segments.flat()),
});

/** Each pixel of a picture as its red and alpha. */
function dots({ pixels }: Picture) {
	return Array.from({ length: pixels.length / 4 }, (_, i) => [
		pixels[i * 4],
		pixels[i * 4 + 3],
	]);
}

const WHITE = [255, 255];
const DIM = [0, 128];
const CLEAR = [0, 0];

describe("PGS", () => {
	const shown = packet(
		10,
		composition(EPOCH, [{ id: 7, x: 100, y: 900 }]),
		PALETTE,
		object(7, 3, 2, RUNS),
		END,
	);
	const cleared = packet(12, composition(NORMAL, []), END);

	it("shows a picture from its time until the next set takes it away", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		// As they come after a seek back.
		track.add(cleared);
		track.add(shown);
		expect(track.at(9.9)).toBeNull();
		expect(track.at(12)).toBeNull();
		const screen = track.at(10);
		expect(screen).toMatchObject({ width: 1920, height: 1080 });
		expect(screen?.pictures[0]).toMatchObject({
			x: 100,
			y: 900,
			width: 3,
			height: 2,
		});
		expect(dots(screen?.pictures[0] as Picture)).toEqual([
			WHITE,
			DIM,
			DIM,
			WHITE,
			WHITE,
			WHITE,
		]);
		expect(track.at(11)).toBe(screen);
	});

	it("shows nothing past the end a set states, where it states one", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		track.add({ ...shown, end: 11 });
		expect(track.at(10.9)?.pictures).toHaveLength(1);
		expect(track.at(11)).toBeNull();
		// No time at all is a muxer's way of not saying.
		track.add({ ...shown, end: 10 });
		expect(track.at(11)?.pictures).toHaveLength(1);
	});

	it("shows and refers to nothing from before it was told to forget", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		track.add(shown);
		expect(track.at(11)?.pictures).toHaveLength(1);
		track.forget();
		expect(track.at(11)).toBeNull();
		const moved = composition(NORMAL, [{ id: 7, x: 5, y: 6 }]);
		track.add(packet(500, moved, END));
		expect(track.at(500)?.pictures).toEqual([]);
	});

	it("draws a set that refers to what an earlier one defined", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		track.add(shown);
		const moved = composition(NORMAL, [
			{ id: 7, x: 5, y: 6, crop: [1, 0, 2, 1] },
		]);
		track.add(packet(11, moved, END));
		const [picture] = track.at(11)?.pictures ?? [];
		expect(picture).toMatchObject({ x: 5, y: 6, width: 2, height: 1 });
		expect(dots(picture)).toEqual([DIM, DIM]);
	});

	it("joins an object that is in parts, and reads long runs", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		const runs = [0, 0xc1, 0x2c, 1, 0, 0];
		const size = [...u24(runs.length + 4), ...u16(300), ...u16(1)];
		const parts = [
			segment(0x15, [...u16(7), 0, 0x80, ...size, ...runs.slice(0, 2)]),
			segment(0x15, [...u16(7), 0, 0x40, ...runs.slice(2)]),
		];
		const placed = composition(EPOCH, [{ id: 7, x: 0, y: 0 }]);
		track.add(packet(0, placed, PALETTE, ...parts, END));
		const [picture] = track.at(0)?.pictures ?? [];
		expect(dots(picture)).toEqual(Array(300).fill(WHITE));
	});

	it("shows as much as there is of a picture that breaks off", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		const placed = composition(EPOCH, [{ id: 7, x: 0, y: 0 }]);
		track.add(packet(0, placed, PALETTE, object(7, 3, 2, RUNS.slice(0, 1))));
		const [picture] = track.at(0)?.pictures ?? [];
		expect(dots(picture)).toEqual([WHITE, ...Array(5).fill(CLEAR)]);
	});

	it("refuses a picture made to fill the memory, and draws the next set", () => {
		const track = pictureTrack("pgs", new Uint8Array());
		const placed = composition(EPOCH, [{ id: 7, x: 0, y: 0 }]);
		track.add(packet(0, placed, PALETTE, object(7, 65_535, 65_535, RUNS)));
		track.add({ ...shown, start: 1 });
		expect(() => track.at(0)).toThrow(RangeError);
		// Once: it is not worked on again for every frame.
		expect(track.at(0.5)).toBeNull();
		expect(track.at(1)?.pictures).toHaveLength(1);
	});

	it("reads no further than a damaged set goes", () => {
		const { bytes } = shown;
		for (let length = 0; length < bytes.length; length++) {
			const track = pictureTrack("pgs", new Uint8Array());
			track.add({ start: 0, end: null, bytes: bytes.slice(0, length) });
			try {
				track.at(0);
			} catch (error) {
				expect(error).toBeInstanceOf(RangeError);
			}
		}
	});
});

describe("VobSub", () => {
	const header = new TextEncoder().encode(
		"size: 720x576\npalette: 000000, ff0000, ffffff, 808080\n",
	);
	/** Four by two at 16, 32: a line of colour 1, then two of 2 and the rest 0. */
	const pixels = [0b0001_0001, 0b1010_0000, 0b0000_0000];
	const top = 4;
	const control = top + pixels.length;
	const commands = [
		...[0x00, 0x03, ...u16(0x0210)],
		...[0x04, ...u16(0x0ff0)],
		...[0x05, ...u24((16 << 12) | 19), ...u24((32 << 12) | 33)],
		...[0x06, ...u16(top), ...u16(top + 1), 0xff],
	];
	const stop = control + 4 + commands.length;
	const unit = new Uint8Array([
		...u16(stop + 6),
		...u16(control),
		...pixels,
		...[...u16(0), ...u16(stop), ...commands],
		// After 88 ticks, about a second.
		...[...u16(88), ...u16(stop), 0x02, 0xff],
	]);

	it("draws both fields in the disc's colours, until it says to stop", () => {
		const track = pictureTrack("vobsub", header);
		track.add({ start: 5, end: 9, bytes: unit });
		const screen = track.at(5);
		expect(screen).toMatchObject({ width: 720, height: 576 });
		const [picture] = screen?.pictures ?? [];
		expect(picture).toMatchObject({ x: 16, y: 32, width: 4, height: 2 });
		const red = [255, 255];
		const clear = [0, 0];
		expect(dots(picture)).toEqual([
			...[red, red, red, red],
			...[red, red, clear, clear],
		]);
		expect(track.at(5.9)).toBe(screen);
		expect(track.at(6.1)).toBeNull();
	});

	it("reads no further than a damaged one goes", () => {
		for (let length = 0; length < unit.length; length++) {
			const track = pictureTrack("vobsub", header);
			track.add({ start: 0, end: null, bytes: unit.slice(0, length) });
			expect(() => track.at(0)).toThrow(RangeError);
			expect(track.at(0)).toBeNull();
		}
	});
});

describe("many large packets", () => {
	const LARGE = 16 * 1024 * 1024;
	/** One buffer, however many packets have it. */
	const padded = (bytes: Uint8Array) => {
		const large = new Uint8Array(LARGE);
		large.set(bytes);
		// Segments no player knows, as long as they get.
		for (let at = bytes.length; at + 3 < LARGE; at += 3 + 0xffff) {
			const length = Math.min(0xffff, LARGE - at - 3);
			large.set([1, ...u16(length)], at);
		}
		return large;
	};
	const pgs = new Uint8Array(
		[
			composition(EPOCH, [{ id: 7, x: 0, y: 0 }]),
			PALETTE,
			object(7, 3, 2, RUNS),
		].flat(),
	);
	/** Two pixels of nothing much, for a second. */
	const vobsub = new Uint8Array([
		...[...u16(0), ...u16(4)],
		...[...u16(0), ...u16(4), 0x00],
		...[0x05, ...u24(1), ...u24(1), 0x06, ...u16(0), ...u16(0), 0xff],
	]);

	it.each([
		["pgs", pgs],
		["vobsub", vobsub],
	] as const)(
		"holds a bounded number of %s, the last ones",
		(format, bytes) => {
			const track = pictureTrack(format, new Uint8Array());
			const large = padded(bytes);
			for (let start = 0; start < 20; start++) {
				track.add({ start, end: start + 1, bytes: large });
			}
			const held = Array.from({ length: 20 }, (_, time) => time).filter(
				(time) => track.at(time) !== null,
			);
			expect(held).toEqual([17, 18, 19]);

			// The same one again takes no more room.
			for (let i = 0; i < 9; i++)
				track.add({ start: 19, end: 20, bytes: large });
			expect(track.at(17)).not.toBeNull();
		},
	);
});
