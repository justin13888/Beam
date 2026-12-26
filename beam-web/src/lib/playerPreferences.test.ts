import { describe, expect, it } from "vitest";
import {
	type CaptionPick,
	PlayerPreferences,
	readAutoplayNext,
	startCaption,
	writeAutoplayNext,
} from "./playerPreferences";
import type { SidecarTextTrack } from "./startTracks";

function track(
	id: string,
	language: string | undefined,
	label: string,
	isDefault = false,
): SidecarTextTrack {
	return { id, src: `/${id}`, type: "vtt", label, language, isDefault };
}

describe("startCaption", () => {
	const tracks = [
		track("en", "eng", "English", true),
		track("es", "spa", "Spanish"),
		track("es-sdh", "spa", "Spanish (SDH)"),
		track("untagged", undefined, "Commentary"),
	];

	it.each<[string, CaptionPick | null, string | undefined]>([
		["the server's choice until the viewer makes one", null, "en"],
		["nothing once they turned captions off", { kind: "off" }, undefined],
		[
			"the same label in the same language",
			{ kind: "track", language: "spa", label: "Spanish (SDH)" },
			"es-sdh",
		],
		[
			"the same language where the label is gone",
			{ kind: "track", language: "spa", label: "Latin American" },
			"es",
		],
		[
			"nothing where the language is gone",
			{ kind: "track", language: "fra", label: "French" },
			undefined,
		],
		[
			"an untagged track by its label",
			{ kind: "track", language: undefined, label: "Commentary" },
			"untagged",
		],
		[
			"nothing for an untagged label that is gone",
			{ kind: "track", language: undefined, label: "Signs" },
			undefined,
		],
	])("shows %s", (_, pick, id) => {
		expect(startCaption(tracks, pick)?.id).toBe(id);
	});
});

describe("PlayerPreferences", () => {
	it("hands the next source the speed and volume of the last", async () => {
		const preferences = new PlayerPreferences();
		expect(await preferences.getPlaybackRate()).toBeNull();
		await preferences.setPlaybackRate(1.5);
		await preferences.setVolume(0.4);
		await preferences.setMuted(true);
		expect(await preferences.getPlaybackRate()).toBe(1.5);
		expect(await preferences.getVolume()).toBe(0.4);
		expect(await preferences.getMuted()).toBe(true);
	});
});

describe("autoplay", () => {
	it("is on until turned off, and stays as it was left", () => {
		expect(readAutoplayNext()).toBe(true);
		writeAutoplayNext(false);
		expect(readAutoplayNext()).toBe(false);
		writeAutoplayNext(true);
		expect(readAutoplayNext()).toBe(true);
	});
});
