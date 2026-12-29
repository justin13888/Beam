import { describe, expect, it, vi } from "vitest";
import type { DemuxError } from "./demuxer";
import {
	MOST_BYTES_AHEAD,
	RangeReader,
	type RangeResponse,
} from "./rangeReader";

const KIB = 1024;
const MIB = 1024 * KIB;

/** A byte that tells every nearby offset apart. */
const byteAt = (offset: number) => (offset * 31 + (offset >> 8)) % 251;

/** A server that delivers `rate` bytes a second, and what it was asked. */
function server(size: number, rate = 100 * MIB) {
	const requests: { offset: number; length: number }[] = [];
	let nowMs = 0;
	const request = (offset: number, length: number): RangeResponse => {
		requests.push({ offset, length });
		nowMs += (length / rate) * 1000;
		return {
			bytes: Uint8Array.from({ length }, (_, i) => byteAt(offset + i)),
		};
	};
	return { reader: new RangeReader(size, request, () => nowMs), requests };
}

function expectBytes(bytes: Uint8Array, offset: number, length: number) {
	expect(bytes).toHaveLength(length);
	expect(bytes.every((byte, i) => byte === byteAt(offset + i))).toBe(true);
}

describe("RangeReader", () => {
	it("serves reads that follow each other from what it holds", () => {
		const { reader, requests } = server(MIB);
		expectBytes(reader.read(0, 100), 0, 100);
		expectBytes(reader.read(100, 50_000), 100, 50_000);
		expect(requests).toEqual([{ offset: 0, length: 128 * KIB }]);
	});

	it("joins a read that runs past what it holds", () => {
		const { reader, requests } = server(MIB);
		reader.read(0, 10);
		const from = 128 * KIB - 5;
		expectBytes(reader.read(from, 300 * KIB), from, 300 * KIB);
		expect(requests[1].offset).toBe(128 * KIB);
	});

	it("asks for more while reading goes straight on, and for little after a jump", () => {
		const { reader, requests } = server(200 * MIB);
		for (let at = 0; at < 20 * MIB; at += 128 * KIB) reader.read(at, 128 * KIB);
		const lengths = requests.map(({ length }) => length);
		expect(lengths.slice(0, 3)).toEqual([128 * KIB, 256 * KIB, 512 * KIB]);
		expect(Math.max(...lengths)).toBe(4 * MIB);

		reader.read(100 * MIB, 10);
		expect(requests.at(-1)).toEqual({ offset: 100 * MIB, length: 128 * KIB });
	});

	/** A request cannot be called off, so a seek waits for the one under way. */
	it("asks for no more than a slow connection brings in half a second", () => {
		const { reader, requests } = server(200 * MIB, MIB);
		for (let at = 0; at < 5 * MIB; at += 128 * KIB) reader.read(at, 128 * KIB);
		const longest = Math.max(...requests.map(({ length }) => length));
		expect(longest).toBeLessThanOrEqual(512 * KIB);
	});

	it("measures the connection by what its requests bring", () => {
		const { reader } = server(MIB, 5 * MIB);
		expect(reader.transfer).toBeNull();
		reader.read(0, 10);
		expect(reader.transfer?.bitsPerSecond).toBeCloseTo(5 * MIB * 8);
	});

	it("never asks for more than the file has", () => {
		const { reader, requests } = server(1000);
		expectBytes(reader.read(990, 10), 990, 10);
		expect(requests).toEqual([{ offset: 990, length: 10 }]);
	});

	it.each<[string, RangeResponse, Partial<DemuxError>]>([
		["a refusal", { status: 404 }, { status: 404 }],
		["a lost connection", { problem: "gone" }, { message: "gone" }],
		["fewer bytes than asked for", { bytes: new Uint8Array(3) }, {}],
	])("reports %s as the source's failure", (_, response, expected) => {
		const reader = new RangeReader(
			MIB,
			() => response,
			() => 0,
		);
		expect(() => reader.read(0, 10)).toThrow(
			expect.objectContaining({ kind: "source", ...expected }),
		);
	});
});

describe("RangeReader reading ahead", () => {
	const SIZE = 64 * MIB;
	/** What one step of the demuxer reads. */
	const STEP = 300 * KIB;
	const settle = () => new Promise((resolve) => setImmediate(resolve));

	/** A server whose answers ahead of time come when the test says. */
	function slowServer() {
		const waited: number[] = [];
		const asked: {
			offset: number;
			length: number;
			signal: AbortSignal;
			/** Send the next `count` bytes. */
			send(count: number): Promise<void>;
			fail(): Promise<void>;
		}[] = [];
		const bytesAt = (offset: number, length: number) =>
			Uint8Array.from({ length }, (_, i) => byteAt(offset + i));
		let isLost = false;
		let nowMs = 0;
		const reader = new RangeReader(
			SIZE,
			(offset, length) => {
				waited.push(offset);
				if (isLost) return { problem: "gone" };
				return { bytes: bytesAt(offset, length) };
			},
			() => {
				nowMs += 10;
				return nowMs;
			},
			(offset, length, signal, onBytes) =>
				new Promise((resolve) => {
					const calledOff = () => resolve({ problem: "called off" });
					signal.addEventListener("abort", calledOff);
					let sent = 0;
					asked.push({
						offset,
						length,
						signal,
						send: async (count) => {
							const part = Math.min(count, length - sent);
							const from = offset + sent;
							sent += part;
							onBytes(bytesAt(from, part));
							if (sent === length) resolve(null);
							await settle();
						},
						fail: async () => {
							resolve({ status: 503 });
							await settle();
						},
					});
				}),
		);
		const underWay = () => asked.filter(({ signal }) => !signal.aborted);
		const lose = () => {
			isLost = true;
		};
		return { reader, waited, asked, underWay, lose };
	}

	/** Steps through the file from `from`, checking every byte. */
	function stepper(reader: RangeReader, from = 0) {
		let at = from;
		return () =>
			reader.step(() => {
				expectBytes(reader.read(at, STEP), at, STEP);
				at += STEP;
				return at;
			});
	}

	it("has the next bytes on their way while the demuxer works on these", async () => {
		const { reader, waited, asked } = slowServer();
		await stepper(reader)();
		expect(waited).toEqual([0]);
		expect(asked).toMatchObject([{ offset: STEP }]);
	});

	it("goes on as soon as enough of an answer is here", async () => {
		const { reader, waited, asked } = slowServer();
		const step = stepper(reader);
		await step();
		const stepped = vi.fn();
		const next = step().then(stepped);
		await asked[0].send(STEP);
		expect(stepped).not.toHaveBeenCalled();
		await asked[0].send(STEP / 2);
		expect(stepped).toHaveBeenCalled();
		await next;
		expect(waited).toEqual([0]);
	});

	it("asks for more just before an answer ends, and not while much of it is to come", async () => {
		const { reader, asked } = slowServer();
		await stepper(reader)();
		await asked[0].send(asked[0].length / 2 - 10);
		expect(asked).toHaveLength(1);
		await asked[0].send(20);
		expect(asked).toHaveLength(2);
		expect(asked[1].offset).toBe(asked[0].offset + asked[0].length);
	});

	it("gives the right bytes however the answers are ordered", async () => {
		const { reader, waited, asked } = slowServer();
		const step = stepper(reader);
		await step();
		await asked[0].send(asked[0].length - 10);
		await asked[1].send(asked[1].length);
		await asked[0].send(10);
		// Over the end of the one and into the other.
		const steps = Math.ceil((asked[0].length + 1) / STEP);
		for (let i = 0; i < steps; i++) await step();
		expect(waited).toEqual([0]);
	});

	it("asks again for what did not arrive, keeps what did, and drops what followed", async () => {
		const { reader, waited, asked } = slowServer();
		const step = stepper(reader);
		await step();
		await asked[0].send(asked[0].length - 10);
		expect(asked).toHaveLength(2);
		await asked[0].fail();
		expect(asked[1].signal.aborted).toBe(true);
		await step();
		expect(waited).toEqual([0]);
		expect(asked[2].offset).toBe(asked[0].offset + asked[0].length - 10);
	});

	it("reads what a step needs itself when it did not arrive ahead", async () => {
		const { reader, waited, asked } = slowServer();
		const step = stepper(reader);
		await step();
		const stepped = step();
		await asked[0].send(1_000);
		await asked[0].fail();
		await stepped;
		expect(waited).toEqual([0, STEP + 1_000]);
	});

	it("reports a lost connection from the read that needs the bytes", async () => {
		const { reader, asked, lose } = slowServer();
		const step = stepper(reader);
		await step();
		lose();
		const reported = expect(step()).rejects.toThrow("gone");
		await asked[0].fail();
		await reported;
	});

	it("answers at once when the viewer goes elsewhere, and calls off what is on its way", async () => {
		const { reader, underWay } = slowServer();
		const step = stepper(reader);
		await step();
		const stepped = step();
		reader.interrupt();
		expect(await stepped).toBeNull();
		expect(underWay()).toEqual([]);

		// Finding the place to go on from is a read of its own.
		reader.read(40 * MIB, 10);
		const next = stepper(reader, 40 * MIB + 10)();
		expect(underWay()).toHaveLength(1);
		expect(underWay()[0].offset).toBeGreaterThan(40 * MIB);
		reader.interrupt();
		await next;
	});

	it("holds a bounded stretch while the demuxer is not asked for more", async () => {
		const { reader, asked } = slowServer();
		await stepper(reader)();
		for (let i = 0; i < asked.length; i++) await asked[i].send(SIZE);
		const last = asked.at(-1);
		const end = last && last.offset + last.length;
		expect(end).toBeGreaterThan(STEP);
		expect(end).toBeLessThanOrEqual(STEP + MOST_BYTES_AHEAD);
	});

	it("asks for nothing past the end of the file", async () => {
		const { reader, asked } = slowServer();
		reader.read(SIZE - 2 * STEP, 10);
		await stepper(reader, SIZE - 2 * STEP + 10)();
		for (const { offset, length } of asked) {
			expect(offset + length).toBeLessThanOrEqual(SIZE);
		}
	});
});
