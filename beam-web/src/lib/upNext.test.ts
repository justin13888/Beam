import { describe, expect, it } from "vitest";
import {
	linkedEpisode,
	nextPlayableEpisode,
	type UpNextSeason,
} from "./upNext";

function ep(id: string, episodeNumber: number, fileId: string | null) {
	return { id, episode_number: episodeNumber, file_id: fileId };
}

/** S1: e1 (file), e2 (file), e3 (no file) · S2: e4 (no file), e5 (file) */
const seasons: UpNextSeason[] = [
	{
		season_number: 1,
		episodes: [ep("e1", 1, "f1"), ep("e2", 2, "f2"), ep("e3", 3, null)],
	},
	{
		season_number: 2,
		episodes: [ep("e4", 1, null), ep("e5", 2, "f5")],
	},
];

describe("linkedEpisode", () => {
	const played = (id: string, file: string | null, last: string | null) => ({
		...ep(id, 1, file),
		user_state: { last_file_id: last },
	});
	// One file holds e1 and e2; the viewer was watching it as e2.
	const show = [
		{
			season_number: 1,
			episodes: [
				played("e1", "double", null),
				played("e2", "double", "double"),
				played("e3", "f3", "f3-sd"),
			],
		},
	];

	it.each([
		["the episode it names", { episodeId: "e1", fileId: "double" }, "e1"],
		["the episode last played as its file", { fileId: "double" }, "e2"],
		["the episode last played in another version", { fileId: "f3-sd" }, "e3"],
		["the episode whose own file it is", { fileId: "f3" }, "e3"],
		[
			"the file's, when the episode is gone",
			{ episodeId: "x", fileId: "f3" },
			"e3",
		],
		["none for a file in no episode", { fileId: "x" }, undefined],
		["none when it names nothing", {}, undefined],
	])("opens %s", (_, link, id) => {
		expect(linkedEpisode(show, link)?.id).toBe(id);
	});
});

describe("nextPlayableEpisode", () => {
	it("passes over an episode in the file that has just been played", () => {
		const double: UpNextSeason[] = [
			{
				season_number: 1,
				episodes: [ep("e1", 1, "f"), ep("e2", 2, "f"), ep("e3", 3, "g")],
			},
		];
		expect(nextPlayableEpisode(double, "e1")?.id).toBe("e3");
	});

	it("returns the next episode in the same season", () => {
		expect(nextPlayableEpisode(seasons, "e1")?.id).toBe("e2");
	});

	it("skips file-less episodes, crossing the season boundary", () => {
		// After e2 comes e3 (no file) and e4 (no file) -- both skipped.
		expect(nextPlayableEpisode(seasons, "e2")?.id).toBe("e5");
	});

	it("advances from a file-less current episode too", () => {
		expect(nextPlayableEpisode(seasons, "e3")?.id).toBe("e5");
	});

	it("returns null after the last playable episode", () => {
		expect(nextPlayableEpisode(seasons, "e5")).toBeNull();
	});

	it("returns null when only file-less episodes remain", () => {
		const tail: UpNextSeason[] = [
			{
				season_number: 1,
				episodes: [ep("e1", 1, "f1"), ep("e2", 2, null), ep("e3", 3, null)],
			},
		];
		expect(nextPlayableEpisode(tail, "e1")).toBeNull();
	});

	it("returns null when the current episode id is not found", () => {
		expect(nextPlayableEpisode(seasons, "missing")).toBeNull();
	});

	it("returns null for a null or undefined current episode id", () => {
		expect(nextPlayableEpisode(seasons, null)).toBeNull();
		expect(nextPlayableEpisode(seasons, undefined)).toBeNull();
	});

	it("returns null when there are no seasons", () => {
		expect(nextPlayableEpisode([], "e1")).toBeNull();
	});

	it("orders by season/episode number, not input order", () => {
		const shuffled: UpNextSeason[] = [
			{
				season_number: 2,
				episodes: [ep("s2e2", 2, "s2e2-file"), ep("s2e1", 1, "s2e1-file")],
			},
			{
				season_number: 1,
				episodes: [ep("s1e2", 2, "s1e2-file"), ep("s1e1", 1, "s1e1-file")],
			},
		];
		expect(nextPlayableEpisode(shuffled, "s1e1")?.id).toBe("s1e2");
		expect(nextPlayableEpisode(shuffled, "s1e2")?.id).toBe("s2e1");
		expect(nextPlayableEpisode(shuffled, "s2e1")?.id).toBe("s2e2");
		expect(nextPlayableEpisode(shuffled, "s2e2")).toBeNull();
	});

	it("does not treat an empty-string file_id as playable", () => {
		const empty: UpNextSeason[] = [
			{
				season_number: 1,
				episodes: [ep("e1", 1, "f1"), ep("e2", 2, "")],
			},
		];
		expect(nextPlayableEpisode(empty, "e1")).toBeNull();
	});
});
