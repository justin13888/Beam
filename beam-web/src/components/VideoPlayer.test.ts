import { VIDEO_TYPES } from "@vidstack/react";
import { describe, expect, it } from "vitest";
import { captionPick, providerType } from "./VideoPlayer";

describe("providerType", () => {
	it("passes on a type Vidstack routes to its video provider", () => {
		expect(providerType("video/webm")).toBe("video/webm");
	});

	it.each([
		["Matroska", "video/x-matroska"],
		["no type", undefined],
		["FFmpeg's demuxer list", "video/mov,mp4,m4a,3gp,3g2,mj2"],
	])("replaces %s with a type Vidstack routes", (_, type) => {
		// A type outside the set loads no provider, so nothing would play.
		expect(VIDEO_TYPES.has(providerType(type))).toBe(true);
	});
});

describe("captionPick", () => {
	const spanish = { label: "Spanish (SDH)", language: "spa" };

	it("remembers the track shown by its label and language", () => {
		expect(captionPick("showing", spanish)).toEqual({
			kind: "track",
			label: "Spanish (SDH)",
			language: "spa",
		});
		expect(
			captionPick("showing", { label: "Subtitles", language: "" }),
		).toEqual({ kind: "track", label: "Subtitles", language: undefined });
	});

	it.each([
		["disabled", spanish],
		["hidden", spanish],
		["showing", undefined],
	] as const)("reads %s as captions off", (mode, track) => {
		expect(captionPick(mode, track)).toEqual({ kind: "off" });
	});
});
