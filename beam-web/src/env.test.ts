import { afterEach, describe, expect, it, vi } from "vitest";

/** `env` as a build with this `C_STREAM_SERVER_URL` would hold it. */
async function originFor(built: string): Promise<string> {
	vi.resetModules();
	vi.stubEnv("C_STREAM_SERVER_URL", built);
	const { env } = await import("@/env");
	return env.C_STREAM_SERVER_URL;
}

describe("C_STREAM_SERVER_URL", () => {
	afterEach(() => {
		vi.unstubAllEnvs();
		vi.resetModules();
	});

	it("is the page's own origin when the build named none", async () => {
		// The image passes the unset build argument through as "".
		expect(await originFor("")).toBe(window.location.origin);
	});

	it("is the origin the build named, wherever the page is served", async () => {
		expect(await originFor("https://api.example.test")).toBe(
			"https://api.example.test",
		);
	});
});
