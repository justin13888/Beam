import { describe, expect, it } from "vitest";
import type { DemuxError } from "./demuxer";
import { RangeReader, type RangeResponse } from "./rangeReader";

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
