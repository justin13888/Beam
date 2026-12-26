import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { DemuxError, Demuxer, type MatroskaOutput } from "./demuxer";

// The built module, driven as the worker drives it, over the files the Rust
// tests use. It has to be built first, so `mise run check:demux-wasm` runs this
// and `ts:test` leaves it out (vitest.config.ts).
const read = (path: string) =>
	new Uint8Array(readFileSync(join(import.meta.dirname, path)));
const module = new WebAssembly.Module(read("beam_demux.wasm"));
const fixture = (name: string) =>
	read(`../../../../beam-client-core/fixtures/${name}`);

function demuxerOver(
	file: Uint8Array,
	read = (offset: number, length: number) =>
		file.subarray(offset, offset + length),
) {
	return new Demuxer(module, read);
}

function drain(demuxer: Demuxer): MatroskaOutput[] {
	const outputs: MatroskaOutput[] = [];
	for (;;) {
		const output = demuxer.next();
		if (output.type === "end") return outputs;
		outputs.push(output);
	}
}

const ascii = (bytes: Uint8Array) => new TextDecoder("latin1").decode(bytes);

describe("Demuxer over the built module", () => {
	it("describes every track and hands over MP4 for the ones selected", () => {
		const file = fixture("h264_aac.mkv");
		const demuxer = demuxerOver(file);
		const { duration, tracks } = demuxer.open(file.length, null);

		expect(duration).toBeCloseTo(0.6, 1);
		expect(tracks.map(({ number, kind }) => [number, kind])).toEqual([
			[1, "video"],
			[2, "audio"],
		]);
		expect(tracks[0].codec).toMatch(/^avc1\.[0-9A-F]{6}$/);
		expect(tracks[1].codec).toBe("mp4a.40.2");
		expect(ascii(demuxer.initSegment(1))).toMatch(/^.{4}ftyp.*moov.*avcC/s);

		demuxer.select(1, 2);
		expect(demuxer.seek(0)).toBe(0);
		const outputs = drain(demuxer);
		expect(new Set(outputs.map((o) => o.type !== "end" && o.track))).toEqual(
			new Set([1, 2]),
		);
		for (const output of outputs) {
			if (output.type !== "segment") throw new Error("only media is here");
			expect(ascii(output.bytes)).toMatch(/^.{4}moof.*mdat/s);
		}
		expect(outputs.find((o) => o.type === "segment")).toMatchObject({
			keyframes: expect.any(Array),
		});
	});

	it("hands over a subtitle's text with its times", () => {
		const file = fixture("h264_srt.mkv");
		const demuxer = demuxerOver(file);
		const { tracks } = demuxer.open(file.length, null);
		expect(tracks[1]).toMatchObject({ kind: "subtitle", text: "subrip" });

		demuxer.select(1, null);
		demuxer.seek(0);
		const captions = drain(demuxer).filter((o) => o.type === "caption");
		expect(captions).toHaveLength(1);
		expect(captions[0]).toMatchObject({ track: 2, start: 0, end: 0.5 });
		expect(ascii(captions[0].bytes)).toBe("Hello");
	});

	it("throws the reader's own error, and reads on once it works again", () => {
		const file = fixture("h264_aac.mkv");
		const refused = new DemuxError("source", "refused", 503);
		let isDown = true;
		const demuxer = demuxerOver(file, (offset, length) => {
			if (isDown) throw refused;
			return file.subarray(offset, offset + length);
		});

		expect(() => demuxer.open(file.length, null)).toThrow(refused);
		isDown = false;
		expect(demuxer.open(file.length, null).tracks).toHaveLength(2);
	});

	it("tells a damaged file from one that could not be read", () => {
		const noise = new Uint8Array(4096);
		expect(() => demuxerOver(noise).open(noise.length, null)).toThrow(
			expect.objectContaining({ kind: "malformed" }),
		);
	});
});
