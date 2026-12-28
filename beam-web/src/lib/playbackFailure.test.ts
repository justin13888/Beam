import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import { BASE_URL, meUnauthenticatedHandler } from "@/test/handlers";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";
import { classifyPlaybackFailure, probeStream } from "./playbackFailure";

describe("classifyPlaybackFailure", () => {
	it.each([
		["the server cannot be reached", 4, "unreachable", true, "network"],
		["the connection dropped mid-file", 2, 206, true, "network"],
		["the session has expired", 4, 401, false, "session"],
		["a proxy refuses a good session", 4, 401, true, "server"],
		["the file is not this viewer's", 4, 403, true, "missing"],
		["the file is gone", 4, 404, true, "missing"],
		["an administrator stopped it", 4, 409, true, "stopped"],
		["the server is failing", 4, 503, true, "server"],
		["the browser cannot decode it", 3, 200, true, "unsupported"],
		["the browser cannot open it", 4, 200, true, "unsupported"],
		["the element does not say", undefined, 200, true, "unknown"],
	] as const)("when %s", (_, code, status, sessionHonoured, kind) => {
		expect(classifyPlaybackFailure(code, { status, sessionHonoured })).toBe(
			kind,
		);
	});
});

describe("probeStream", () => {
	const url = `${BASE_URL}/v1/files/f/stream`;

	it("asks about the stream without fetching it", async () => {
		const requests = recordRequests();
		server.use(http.head(url, () => new HttpResponse(null, { status: 200 })));
		expect(await probeStream(url)).toEqual({
			status: 200,
			sessionHonoured: true,
		});
		expect(requests.all().map((r) => r.method)).toEqual(["HEAD"]);
	});

	it("checks the session behind a 401", async () => {
		server.use(http.head(url, () => problem(401, "No session")));
		expect(await probeStream(url)).toEqual({
			status: 401,
			sessionHonoured: true,
		});
		server.use(meUnauthenticatedHandler);
		expect(await probeStream(url)).toEqual({
			status: 401,
			sessionHonoured: false,
		});
	});

	it("reads no answer as an unreachable server", async () => {
		server.use(http.head(url, () => HttpResponse.error()));
		expect((await probeStream(url)).status).toBe("unreachable");
	});
});
