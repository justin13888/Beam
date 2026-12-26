import { describe, expect, it } from "vitest";
import { apiError } from "@/lib/problem";
import { shouldRetry } from "./root-provider";

describe("a query that failed", () => {
	it.each([
		["the connection was lost", new TypeError("Failed to fetch"), true],
		["the server broke", refusal(500), true],
		["the server is busy", refusal(429), true],
		["the session ended", refusal(401), false],
		["the viewer may not", refusal(403), false],
		["there is no such thing", refusal(404), false],
	])("when %s", (_, error, isRetried) => {
		expect(shouldRetry(0, error)).toBe(isRetried);
	});

	it("is given up on in the end", () => {
		expect(shouldRetry(3, refusal(500))).toBe(false);
	});
});

function refusal(status: number): Error {
	return apiError(
		{ type: "about:blank", title: "Refused", status, detail: "Refused" },
		"Refused",
	);
}
