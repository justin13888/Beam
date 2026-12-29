import { describe, expect, it } from "vitest";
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

	/** A server whose answers ahead of time come when the test says. */
	function slowServer() {
		const waited: number[] = [];
		const asked: {
			offset: number;
			length: number;
			signal: AbortSignal;
			answer(response?: RangeResponse): Promise<void>;
		}[] = [];
		const bytesAt = (offset: number, length: number) => ({
			bytes: Uint8Array.from({ length }, (_, i) => byteAt(offset + i)),
		});
		let isLost = false;
		let nowMs = 0;
		const reader = new RangeReader(
			SIZE,
			(offset, length) => {
				waited.push(offset);
				return isLost ? { problem: "gone" } : bytesAt(offset, length);
			},
			() => {
				nowMs += 10;
				return nowMs;
			},
			(offset, length, signal) =>
				new Promise((resolve) => {
					signal.addEventListener("abort", () =>
						resolve({ problem: "called off" }),
					);
					asked.push({
						offset,
						length,
						signal,
						answer: async (response = bytesAt(offset, length)) => {
							resolve(response);
							await settle();
						},
					});
				}),
		);
		const underWay = () => asked.filter(({ signal }) => !signal.aborted);
		return {
			reader,
			waited,
			asked,
			underWay,
			lose: () => {
				isLost = true;
			},
		};
	}
	const settle = () => new Promise((resolve) => setImmediate(resolve));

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
		const step = stepper(reader);
		await step();
		expect(waited).toEqual([0]);
		expect(asked).toHaveLength(3);
		// One straight after the other, from where the first request ended.
		let end = STEP;
		for (const { offset, length } of asked) {
			expect(offset).toBe(end);
			end += length;
		}
	});

	it("gives the right bytes however the answers are ordered", async () => {
		const { reader, waited, asked } = slowServer();
		const step = stepper(reader);
		await step();
		const steps = [step(), step(), step()];
		for (const { answer } of asked.slice(0, 3).reverse()) await answer();
		for (let i = 3; i < asked.length && i < 9; i++) await asked[i].answer();
		await Promise.all(steps);
		expect(waited).toEqual([0]);
	});

	it("asks again for what did not arrive, and drops what followed it", async () => {
		const { reader, waited, asked } = slowServer();
		const step = stepper(reader);
		await step();
		const stepped = step();
		await asked[1].answer();
		await asked[0].answer({ status: 503 });
		await stepped;
		expect(waited).toEqual([0, STEP]);
		expect(asked[2].signal.aborted).toBe(true);
	});

	it("reports a lost connection from the read that needs the bytes", async () => {
		const { reader, asked, lose } = slowServer();
		const step = stepper(reader);
		await step();
		lose();
		const stepped = step();
		await asked[0].answer({ problem: "gone" });
		await expect(stepped).rejects.toThrow("gone");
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
		expect(underWay()).toHaveLength(3);
		for (const { offset } of underWay()) {
			expect(offset).toBeGreaterThan(40 * MIB);
		}
		reader.interrupt();
		await next;
	});

	it("holds a bounded stretch, however far the demuxer has got", async () => {
		const { reader, asked } = slowServer();
		const step = stepper(reader);
		let answered = 0;
		for (let i = 0; i < 30; i++) {
			const stepped = step();
			await settle();
			while (answered < asked.length) await asked[answered++].answer();
			const position = (await stepped) as number;
			const last = asked.at(-1);
			if (!last) continue;
			expect(last.offset + last.length).toBeLessThanOrEqual(
				position + MOST_BYTES_AHEAD,
			);
		}
	});

	it("asks for nothing past the end of the file", async () => {
		const { reader, asked } = slowServer();
		reader.read(SIZE - 2 * STEP, 10);
		const step = stepper(reader, SIZE - 2 * STEP + 10);
		await step();
		for (const { offset, length } of asked) {
			expect(offset + length).toBeLessThanOrEqual(SIZE);
		}
	});
});
