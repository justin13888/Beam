import { deflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { inflate } from "./inflate";

const deflated = (bytes: Uint8Array) => new Uint8Array(deflateSync(bytes));

describe("inflate", () => {
	it("undoes what a muxer did to a subtitle", async () => {
		const stored = "Hello there. ".repeat(5000);
		const bytes = await inflate(deflated(new TextEncoder().encode(stored)));
		expect(new TextDecoder().decode(bytes ?? undefined)).toBe(stored);
	});

	it("takes damaged bytes for nothing", async () => {
		const bytes = deflated(new Uint8Array(1000));
		expect(await inflate(bytes.slice(0, -5))).toBeNull();
		expect(await inflate(new TextEncoder().encode("not zlib"))).toBeNull();
	});

	it("stops at the limit, however little is stored", async () => {
		const bomb = deflated(new Uint8Array(8 * 1024 * 1024));
		expect(bomb.length).toBeLessThan(10_000);
		expect(await inflate(bomb, 1024 * 1024)).toBeNull();
	});
});
