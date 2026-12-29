import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { TextTrackList } from "@vidstack/react";
import { HttpResponse, http } from "msw";
import {
	afterEach,
	beforeEach,
	describe,
	expect,
	it,
	onTestFinished,
	vi,
} from "vitest";
import type { components } from "@/api.gen";
import type { WorkerResponse } from "@/lib/matroska/protocol";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { server } from "@/test/server";

type MediaSource = components["schemas"]["MediaSource"];

// Unlike `media.$id.test.tsx`, this file mounts the real `VideoPlayer`, so it
// asserts what the page puts on the media element itself rather than what it
// hands a stand-in.

beforeEach(() => {
	// jsdom's `canPlayType` answers "" for every type, so without this the page
	// finds nothing playable and mounts no player.
	vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue(
		"probably",
	);
});

afterEach(async () => {
	// The player's seek bar places its preview a frame after it is set up, and
	// throws if it was unmounted by then, as `test/setup.ts` does after this.
	await new Promise(requestAnimationFrame);
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
});

function serveMovie(overrides: Partial<MediaSource> = {}) {
	const movie = factory.movie({ id: "movie-1", file_id: "file-hd" });
	server.use(
		http.get(`${BASE_URL}/v1/media/:id`, () =>
			HttpResponse.json({ media_type: "movie", ...movie }),
		),
		http.get(`${BASE_URL}/v1/media/:id/sources`, () =>
			HttpResponse.json<components["schemas"]["MediaSourceConnection"]>(
				factory.connection([
					factory.mediaSource({
						file_id: "file-hd",
						video_tracks: [
							{
								index: 0,
								codec: "h264",
								width: 1920,
								height: 1080,
								frame_rate: 24,
								bit_rate: 5_000_000,
								hdr_format: null,
							},
						],
						...overrides,
					}),
				]),
			),
		),
	);
}

/** The names of the text tracks the player's menu lists, kept current. */
function recordListedTracks() {
	const listed = new Set<string>();
	const { add, remove } = TextTrackList.prototype;
	vi.spyOn(TextTrackList.prototype, "add").mockImplementation(function (
		this: TextTrackList,
		track,
	) {
		listed.add(track.label ?? "");
		return add.call(this, track);
	});
	vi.spyOn(TextTrackList.prototype, "remove").mockImplementation(function (
		this: TextTrackList,
		track,
	) {
		listed.delete(track.label);
		return remove.call(this, track);
	});
	return listed;
}

function textTrack(label: string, language: string) {
	return {
		id: "1",
		kind: "subtitles",
		label,
		language,
		mode: "disabled",
		cues: [],
	};
}

/** Stands in for a browser that exposes the text tracks of an MP4, as jsdom
 * reads no file. */
function exposeTextTracks() {
	const native = Object.assign(new EventTarget(), {
		tracks: [] as object[],
		onaddtrack: null as ((event: Event) => void) | null,
		[Symbol.iterator]() {
			return this.tracks[Symbol.iterator]();
		},
	});
	native.addEventListener("addtrack", (event) => native.onaddtrack?.(event));
	vi.spyOn(HTMLMediaElement.prototype, "textTracks", "get").mockReturnValue(
		native as unknown as globalThis.TextTrackList,
	);
	// jsdom has none, and the seek bar makes one once the player is set up.
	vi.stubGlobal("VTTCue", class {});
	// Nor does it give a `<track>` its text track, which the player reads as soon
	// as it adds one.
	const owned = new WeakMap<HTMLTrackElement, object>();
	Object.defineProperty(HTMLTrackElement.prototype, "track", {
		get(this: HTMLTrackElement) {
			const track = owned.get(this) ?? textTrack(this.label, this.srclang);
			owned.set(this, track);
			return track;
		},
		configurable: true,
	});
	onTestFinished(() => {
		Reflect.deleteProperty(HTMLTrackElement.prototype, "track");
	});
	return Object.assign(native, {
		/** The player sets its element up only once it is on screen, which
		 * nothing is in jsdom, so it is asked to. */
		watched: () =>
			waitFor(() => {
				document
					.querySelector("[data-media-player]")
					?.dispatchEvent(new Event("media-start-loading"));
				expect(native.onaddtrack).not.toBeNull();
			}),
		/** Adds a track to the element's list, as the browser does. */
		offer(track: object) {
			native.tracks.push(track);
			native.dispatchEvent(Object.assign(new Event("addtrack"), { track }));
		},
	});
}

function subtitle(
	overrides: Partial<components["schemas"]["SubtitleTrack"]>,
): components["schemas"]["SubtitleTrack"] {
	return {
		origin: "embedded",
		index: null,
		sidecar_id: null,
		codec: "subrip",
		language: null,
		title: null,
		is_default: false,
		is_forced: false,
		is_hearing_impaired: false,
		is_text: true,
		url: null,
		webvtt_url: null,
		...overrides,
	};
}

describe("/media/$id (player element)", () => {
	it("explains a file that will not open, though only its <source> says so", async () => {
		serveMovie();
		server.use(
			http.head(`${BASE_URL}/v1/files/file-hd/stream`, () =>
				problem(404, "Gone"),
			),
		);
		const { container } = renderRoute("/media/movie-1");
		await waitFor(() =>
			expect(container.querySelector("video")).not.toBeNull(),
		);
		// What a browser does with a `<source>` it cannot load; Vidstack only
		// adds one once the player is on screen, which jsdom never says.
		const source = document.createElement("source");
		container.querySelector("video")?.append(source);
		source.dispatchEvent(new Event("error"));

		expect(await screen.findByRole("alert")).toHaveTextContent(
			"This file is no longer available to you.",
		);
	});

	it("puts the video element in credentialed CORS mode, so the session cookie goes with the subtitle files", async () => {
		serveMovie();
		const { container } = renderRoute("/media/movie-1");

		await waitFor(() => {
			const video = container.querySelector("video");
			expect(video).not.toBeNull();
			expect(video).toHaveAttribute("crossorigin", "use-credentials");
		});
	});

	it("shows the stats only once asked, and copies them without naming the title, the file or the server", async () => {
		const user = userEvent.setup();
		const copied = vi.spyOn(navigator.clipboard, "writeText");
		serveMovie({
			edition: "Director's Cut",
			audio_tracks: [
				{
					index: 1,
					codec: "aac",
					language: "eng",
					title: "Commentary",
					channels: 2,
					channel_layout: "stereo",
					sample_rate: 48_000,
					bit_rate: null,
					is_default: true,
					is_forced: false,
				},
			],
		});
		renderRoute("/media/movie-1");
		const toggle = await screen.findByRole("button", {
			name: "Stats for nerds",
		});
		expect(
			screen.queryByRole("region", { name: "Stats for nerds" }),
		).toBeNull();

		await user.click(toggle);
		const stats = screen.getByRole("region", { name: "Stats for nerds" });
		expect(stats).toHaveTextContent("H264 · 1920x1080 · 24 fps");
		expect(stats).toHaveTextContent("AAC · stereo · 48 kHz");

		await user.click(screen.getByRole("button", { name: "Copy stats" }));
		await screen.findByText(/^Stats copied/);
		const report = copied.mock.calls[0][0];
		expect(report).toContain("Video: H264 · 1920x1080 · 24 fps");
		const title = screen.getByRole("heading", { level: 1 }).textContent;
		for (const secret of [
			title,
			"Director's Cut",
			"Commentary",
			"movie-1",
			"file-hd",
			new URL(BASE_URL).host,
		]) {
			expect(report).not.toContain(secret);
		}

		await user.click(screen.getByRole("button", { name: "Close stats" }));
		expect(
			screen.queryByRole("region", { name: "Stats for nerds" }),
		).toBeNull();
	});

	it("follows the audio track the browser's own controls choose", async () => {
		const track = {
			title: null,
			channels: 2,
			channel_layout: "stereo",
			sample_rate: 48_000,
			bit_rate: null,
			is_default: false,
			is_forced: false,
		};
		serveMovie({
			audio_tracks: [
				{ ...track, index: 1, codec: "aac", language: "eng" },
				{ ...track, index: 2, codec: "opus", language: "jpn" },
			],
		});
		const { container } = renderRoute("/media/movie-1");
		await waitFor(() =>
			expect(container.querySelector("video")).not.toBeNull(),
		);
		const audioTracks = [{ enabled: true }, { enabled: false }];
		const video = container.querySelector("video") as HTMLVideoElement;
		Object.defineProperty(video, "audioTracks", { value: audioTracks });
		await userEvent.click(
			await screen.findByRole("button", { name: "Stats for nerds" }),
		);
		const stats = screen.getByRole("region", { name: "Stats for nerds" });
		// The page can be told of its element only after the element is there, and
		// the panel then waits for its next reading.
		await waitFor(() => expect(stats).toHaveTextContent("AAC · stereo"), {
			timeout: 3_000,
		});

		// Nothing tells the page: only the next reading can.
		audioTracks[0].enabled = false;
		audioTracks[1].enabled = true;
		await waitFor(() => expect(stats).toHaveTextContent("OPUS · stereo"), {
			timeout: 3_000,
		});
	});

	it("lists the subtitle files beside a file it plays as it is, and names the subtitles inside it", async () => {
		const listed = recordListedTracks();
		serveMovie({
			subtitle_tracks: [
				subtitle({ index: 2, codec: "mov_text", language: "eng" }),
				subtitle({
					index: 3,
					codec: "mov_text",
					language: "ger",
					is_forced: true,
				}),
				subtitle({
					origin: "sidecar",
					sidecar_id: "s1",
					language: "fra",
					url: "/v1/files/file-hd/subtitles/s1",
					webvtt_url: "/v1/files/file-hd/subtitles/s1/webvtt",
				}),
			],
		});
		renderRoute("/media/movie-1");

		await waitFor(() => expect([...listed]).toEqual(["French"]));
		expect(
			screen.getByText(/^Subtitles that can't be shown here:/),
		).toHaveTextContent(
			"English (MP4 text), German (Forced) (MP4 text). Another player may show them.",
		);
	});

	it("does not call a subtitle inside the file unavailable once the browser offers it", async () => {
		const native = exposeTextTracks();
		const listed = recordListedTracks();
		serveMovie({
			subtitle_tracks: ["eng", "ger"].map((language, index) =>
				subtitle({ index: index + 2, codec: "mov_text", language }),
			),
		});
		renderRoute("/media/movie-1");
		const notice = await screen.findByText(/^Subtitles that can't be shown/);
		expect(notice).toHaveTextContent("English (MP4 text), German (MP4 text)");
		await native.watched();

		native.offer(textTrack("English", "en"));

		await waitFor(() => expect(notice).not.toHaveTextContent("English"));
		expect(notice).toHaveTextContent("German (MP4 text)");
		expect([...listed]).toEqual(["English"]);

		// Another file loads: its element forgets the track, with no
		// `removetrack` to say so.
		native.tracks.length = 0;
		document.querySelector("video")?.dispatchEvent(new Event("emptied"));
		await waitFor(() => expect(notice).toHaveTextContent("English (MP4 text)"));
	});

	it("still names a subtitle inside the file when the player shows a subtitle file in the same language", async () => {
		const native = exposeTextTracks();
		serveMovie({
			subtitle_tracks: [
				// Never offered, Japanese keeps the notice up whatever else leaves it.
				...["eng", "ger", "jpn"].map((language, index) =>
					subtitle({ index: index + 2, codec: "mov_text", language }),
				),
				subtitle({
					origin: "sidecar",
					sidecar_id: "s1",
					language: "eng",
					url: "/v1/files/file-hd/subtitles/s1",
					webvtt_url: "/v1/files/file-hd/subtitles/s1/webvtt",
				}),
			],
		});
		const { container } = renderRoute("/media/movie-1");
		const notice = await screen.findByText(/^Subtitles that can't be shown/);
		await native.watched();

		// The one the player itself adds for the subtitle file.
		const own = await waitFor(() => {
			const element = container.querySelector<HTMLTrackElement>("video track");
			expect(element).not.toBeNull();
			return element as HTMLTrackElement;
		});
		expect(own.track.language).toBe("eng");
		native.offer(own.track);
		// One from the file, whose leaving the notice says the list was read.
		native.offer(textTrack("German", "de"));

		await waitFor(() => expect(notice).not.toHaveTextContent("German"));
		expect(notice).toHaveTextContent("English (MP4 text)");
	});

	describe("with a Matroska file the browser cannot open", () => {
		/** What the page sent the demuxer's worker, which jsdom cannot run. */
		let sent: { id: number; call: string; args: unknown[] }[];
		let opened: EventTarget[];
		let answer: (response: WorkerResponse) => void;

		beforeEach(() => {
			sent = [];
			opened = [];
			vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation(
				(type) => (type.startsWith("video/mp4") ? "probably" : ""),
			);
			vi.stubGlobal(
				"MediaSource",
				class extends EventTarget {
					static isTypeSupported = (type: string) =>
						/^(video|audio)\/mp4/.test(type) && !/ac-3/.test(type);
					addSourceBuffer = () => ({ buffered: { length: 0 } });
					constructor() {
						super();
						opened.push(this);
					}
				},
			);
			vi.stubGlobal(
				"Worker",
				class {
					onmessage: ((event: MessageEvent) => void) | null = null;
					constructor() {
						answer = (data) =>
							this.onmessage?.(new MessageEvent("message", { data }));
					}
					postMessage(request: (typeof sent)[number]) {
						sent.push(request);
					}
					terminate() {}
				},
			);
			vi.stubGlobal(
				"URL",
				Object.assign(class extends URL {}, {
					createObjectURL: () => "blob:film",
					revokeObjectURL: () => {},
				}),
			);
			const track = {
				title: null,
				channels: 2,
				channel_layout: "stereo",
				sample_rate: 48_000,
				bit_rate: null,
				is_default: false,
				is_forced: false,
			};
			serveMovie({
				container_format: "matroska,webm",
				audio_tracks: [
					{ ...track, index: 1, codec: "truehd", language: "eng" },
					{ ...track, index: 2, codec: "aac", language: "eng" },
					{ ...track, index: 3, codec: "aac", language: "jpn" },
					{ ...track, index: 4, codec: "dts", language: "fra" },
				],
				default_audio_track_index: 0,
				subtitle_tracks: ["eng", "ger"].map((language, index) =>
					subtitle({ index: index + 5, language }),
				),
			});
		});

		afterEach(() => {
			vi.unstubAllGlobals();
		});

		it("offers each audio track, says which it cannot play, and starts beside the server's choice", async () => {
			renderRoute("/media/movie-1");
			const audio = await screen.findByRole("combobox", { name: "Audio" });

			expect(
				screen.getByRole("option", { name: /English \(TRUEHD stereo\) — / }),
			).toBeDisabled();
			expect(audio).toHaveDisplayValue("English (AAC stereo)");
			await userEvent.selectOptions(audio, "Japanese (AAC stereo)");
			expect(audio).toHaveDisplayValue("Japanese (AAC stereo)");
		});

		it("says when it decodes the sound itself, and only then", async () => {
			renderRoute("/media/movie-1");
			const audio = await screen.findByRole("combobox", { name: "Audio" });
			expect(screen.queryByText(/can use more battery/)).toBeNull();
			await userEvent.selectOptions(audio, "French (DTS stereo)");
			expect(screen.getByText(/can use more battery/)).toHaveTextContent(
				"DTS sound",
			);
		});

		it("hands the file to the demuxer once the element asks for it", async () => {
			const { container } = renderRoute("/media/movie-1");
			await waitFor(() => {
				expect(container.querySelector("video")).not.toBeNull();
				expect(opened.length).toBeGreaterThan(0);
			});
			expect(sent).toEqual([]);

			opened.at(-1)?.dispatchEvent(new Event("sourceopen"));
			await waitFor(() => expect(sent).toHaveLength(1));
			expect(sent[0]).toMatchObject({
				call: "open",
				args: [
					{
						url: `${BASE_URL}/v1/files/file-hd/stream`,
						sizeBytes: expect.any(Number),
					},
				],
			});
		});

		it("shows in the stats how fast the worker says the file arrives", async () => {
			const { container } = renderRoute("/media/movie-1");
			await waitFor(() => {
				expect(container.querySelector("video")).not.toBeNull();
				expect(opened.length).toBeGreaterThan(0);
			});
			opened.at(-1)?.dispatchEvent(new Event("sourceopen"));
			await waitFor(() => expect(sent).toHaveLength(1));
			await userEvent.click(
				screen.getByRole("button", { name: "Stats for nerds" }),
			);
			const stats = screen.getByRole("region", { name: "Stats for nerds" });
			expect(stats).not.toHaveTextContent("Connection");

			answer({
				id: sent[0].id,
				transfer: { bitsPerSecond: 45_200_000 },
				result: { duration: 60, tracks: [] },
			});

			await waitFor(
				() => expect(stats).toHaveTextContent("Connection45.2 Mbps"),
				{ timeout: 3_000 },
			);
		});

		it("stops offering the tracks the demuxer cannot read, and says why", async () => {
			const listed = recordListedTracks();
			renderRoute("/media/movie-1");
			await waitFor(() => expect(opened.length).toBeGreaterThan(0));
			await waitFor(() => expect([...listed]).toEqual(["English", "German"]));
			expect(screen.queryByText(/^Subtitles that can't be shown/)).toBeNull();
			opened.at(-1)?.dispatchEvent(new Event("sourceopen"));
			await waitFor(() => expect(sent).toHaveLength(1));

			answer({
				id: sent[0].id,
				result: {
					duration: 60,
					tracks: [
						{ number: 1, kind: "video", codec: "avc1.64001F" },
						{ number: 2, kind: "audio", problem: "A_TRUEHD is not supported" },
						{ number: 3, kind: "audio", codec: "mp4a.40.2" },
						{
							number: 4,
							kind: "audio",
							problem: "its frames are stored encrypted",
						},
						{
							number: 5,
							kind: "audio",
							problem: "A_DTS is not supported",
							isDecodable: true,
						},
						{
							number: 6,
							kind: "subtitle",
							problem: "its frames are stored compressed",
						},
						{ number: 7, kind: "subtitle", text: "subrip" },
					],
				},
			});

			expect(
				await screen.findByText(/^Subtitles in this file that can't be read:/),
			).toHaveTextContent("English (its frames are stored compressed)");
			expect([...listed]).toEqual(["German"]);
			expect(
				screen.getByRole("option", {
					name: "Japanese (AAC stereo) — its frames are stored encrypted",
				}),
			).toBeDisabled();
		});
	});
});
