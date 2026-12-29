import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
import type { VideoPlayerProps } from "@/components/VideoPlayer";
import { forgetLinkSpeeds } from "@/lib/linkSpeed";
import type { PlayerController } from "@/lib/playerController";
import * as factory from "@/test/factories";
import { BASE_URL, meUnauthenticatedHandler } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

// How the page behaves as a title plays: what it starts, what it reports, and
// what it does when playback stalls, fails or ends. Vidstack needs a real
// media element, which jsdom lacks, so a stand-in hands these tests the props
// the page gave the player and they raise the player's events themselves. What
// turns the element's own events into these is `lib/playerController.ts`: the
// stand-in runs a real one over `stage.element`, for the tests of the two
// together.
const stage = vi.hoisted(() => ({
	props: null as VideoPlayerProps | null,
	controller: null as PlayerController | null,
	element: { currentTime: 0, duration: 1_000 },
	mounts: 0,
}));

vi.mock("@/components/VideoPlayer", async () => {
	const { useEffect, useState } = await import("react");
	const { PlayerController } = await import("@/lib/playerController");
	return {
		VideoPlayer: (props: VideoPlayerProps) => {
			const { src, startKey, startTime } = props;
			const [controller] = useState(
				() =>
					new PlayerController(
						() => stage.element,
						() => ({
							...stage.props,
							onStarted: () => stage.props?.onStarted?.(null),
						}),
						() => performance.now(),
					),
			);
			useEffect(() => {
				stage.props = props;
				stage.controller = controller;
			});
			useEffect(() => {
				controller.load({ src, startKey, startTime });
			}, [controller, src, startKey, startTime]);
			useEffect(() => {
				stage.mounts += 1;
				return () => {
					controller.stop();
					stage.props = null;
					stage.controller = null;
				};
			}, [controller]);
			return <div data-testid="video-player">{props.children}</div>;
		},
	};
});

type Schemas = components["schemas"];
type MediaSource = Schemas["MediaSource"];
type UserTitleState = Schemas["UserTitleState"];

beforeEach(() => {
	forgetLinkSpeeds();
	stage.mounts = 0;
	stage.element = { currentTime: 0, duration: 1_000 };
	vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue(
		"probably",
	);
});

afterEach(() => {
	vi.restoreAllMocks();
});

function player(): VideoPlayerProps {
	if (!stage.props) throw new Error("no player is on the page");
	return stage.props;
}

/** Raise one of the player's events. */
async function raise(event: (props: VideoPlayerProps) => void) {
	// Not what a handler returns: the page may still be looking into it.
	await act(async () => {
		event(player());
	});
}

async function playTo(secs: number, durationSecs = 1_000) {
	await raise((p) => p.onStarted?.(null));
	await raise((p) => p.onPlayingChange?.(true));
	await raise((p) => p.onPosition?.(secs, durationSecs, false));
}

/** Raise the media element's own events, through the controller. */
async function element(events: (controller: PlayerController) => void) {
	await act(async () => {
		if (!stage.controller) throw new Error("no player is on the page");
		events(stage.controller);
	});
}

/** The viewer presses play, and the element plays up to `secs`. */
async function elementPlaysTo(secs: number) {
	await element((controller) => {
		controller.canPlay();
		controller.play();
		controller.playing();
		controller.seeked();
		stage.element.currentTime = secs;
		controller.timeUpdate();
	});
}

/** Give the page its element, where `stage.element` plays, with the film
 * buffered from its beginning to `secs`. */
async function showBuffered(secs: number) {
	const video = document.createElement("video");
	Object.defineProperties(video, {
		buffered: { value: { length: 1, start: () => 0, end: () => secs } },
		currentTime: { get: () => stage.element.currentTime },
	});
	await raise((p) => p.onVideo?.(video));
}

/** The element fails mid-play, and the server stays out of reach until the
 * player gives up on it. */
async function loseConnection() {
	await raise((p) => p.onError?.(2));
	await screen.findByText("Reconnecting…");
	const later = performance.now() + 60_000;
	vi.spyOn(performance, "now").mockReturnValue(later);
	window.dispatchEvent(new Event("online"));
	await screen.findByRole("alert");
}

/** Hold back the server's answer about movie-1, over a cached position. */
function holdStoredPosition(cachedSecs: number) {
	const queryClient = new QueryClient();
	queryClient.setQueryData(["media", "movie-1"], {
		media_type: "movie",
		...factory.movie({
			id: "movie-1",
			user_state: stoppedAt(cachedSecs, "hd"),
		}),
	});
	let answer = () => {};
	const answered = new Promise<void>((resolve) => {
		answer = resolve;
	});
	server.use(
		http.get(`${BASE_URL}/v1/media/movie-1`, async () => {
			await answered;
		}),
	);
	return { queryClient, answer: () => answer() };
}

/** Wait for the player to be given a file and somewhere to start it. */
async function starts(fileId: string, startTime: number) {
	await waitFor(() => {
		expect(player().src).toBe(`${BASE_URL}/v1/files/${fileId}/stream`);
		expect(player().startTime).toBe(startTime);
	});
}

function source(
	fileId: string,
	height: number,
	overrides: Partial<MediaSource> = {},
): MediaSource {
	return factory.mediaSource({
		file_id: fileId,
		size_bytes: height * 1_000_000,
		video_tracks: [
			{
				index: 0,
				codec: "h264",
				width: height * 2,
				height,
				frame_rate: 24,
				bit_rate: height * 5_000,
				hdr_format: null,
			},
		],
		...overrides,
	});
}

function parts(durations: Record<string, number>) {
	return Object.entries(durations).map(([file_id, duration_secs], i) => ({
		file_id,
		part_number: i + 1,
		size_bytes: 512,
		duration_secs,
		subtitle_tracks: [],
		stream_url: `/v1/files/${file_id}/stream`,
		download_url: `/v1/files/${file_id}/download`,
	}));
}

const PLAYED_AT = "2026-01-01T00:00:00Z";

function stoppedAt(
	position_secs: number,
	last_file_id: string,
	duration_secs = 1_000,
): UserTitleState {
	return factory.userTitleState({
		position_secs,
		duration_secs,
		last_file_id,
		last_played_at: PLAYED_AT,
	});
}

function serveMovie(sources: MediaSource[], user_state?: UserTitleState) {
	const movie = factory.movie({
		id: "movie-1",
		file_id: sources[0].file_id,
		...(user_state && { user_state }),
	});
	server.use(
		http.get(`${BASE_URL}/v1/media/movie-1`, () =>
			HttpResponse.json({ media_type: "movie", ...movie }),
		),
		http.get(`${BASE_URL}/v1/media/movie-1/sources`, () =>
			HttpResponse.json(factory.connection(sources)),
		),
	);
}

/** Two episodes, each with its own 1080p file, `file-<id>`, in one season or
 * one each. */
function serveShow(
	states: Record<string, UserTitleState> = {},
	{ isSeasonEach = false } = {},
) {
	const episodes = ["ep-1", "ep-2"].map((id, i) =>
		factory.episode({
			id,
			episode_number: i + 1,
			title: ["Pilot", "Second"][i],
			file_id: `file-${id}`,
			...(states[id] && { user_state: states[id] }),
		}),
	);
	const show = factory.show({
		id: "show-1",
		seasons: isSeasonEach
			? episodes.map((episode, i) =>
					factory.season({
						id: `season-${i + 1}`,
						season_number: i + 1,
						episodes: [episode],
					}),
				)
			: [factory.season({ episodes })],
	});
	server.use(
		http.get(`${BASE_URL}/v1/media/show-1`, () =>
			HttpResponse.json({ media_type: "show", ...show }),
		),
		http.get(`${BASE_URL}/v1/media/:id/sources`, ({ params }) =>
			HttpResponse.json(
				factory.connection([
					source(`file-${params.id}`, 1080),
					source(`file-${params.id}-sd`, 480),
				]),
			),
		),
	);
}

/** Every position sent, as `file@seconds`. */
function recordPositions() {
	const requests = recordRequests();
	return () =>
		requests
			.all()
			.filter((r) => r.method === "PUT")
			.map((r) => {
				const file = r.path.split("/")[3];
				const body = r.body as { position_secs: number } | undefined;
				return `${file}@${body?.position_secs}`;
			});
}

/** Every telemetry event sent, by list. */
function recordTelemetry() {
	const requests = recordRequests();
	return () => {
		const events: Record<string, unknown[]> = {};
		for (const { body } of requests.matching(
			"POST",
			"/v1/telemetry/playback",
		)) {
			for (const [list, sent] of Object.entries(body ?? {})) {
				if (Array.isArray(sent)) {
					events[list] = [...(events[list] ?? []), ...sent];
				}
			}
		}
		return events;
	};
}

describe("a series opened by file", () => {
	it("opens the episode the link names, with its versions and what is next", async () => {
		serveShow();
		renderRoute("/media/show-1?fileId=file-ep-1-sd&episodeId=ep-1");
		await starts("file-ep-1-sd", 0);
		expect(screen.getByRole("combobox", { name: "Version" })).toHaveValue(
			"file-ep-1-sd",
		);
		expect(screen.getByText("Up next: 2. Second")).toBeInTheDocument();
		expect(screen.getByRole("button", { name: /Pilot/ })).toHaveAttribute(
			"aria-current",
			"true",
		);
	});

	it("finds the episode of a link that names only the file", async () => {
		serveShow({ "ep-2": stoppedAt(300, "file-ep-2-sd") });
		renderRoute("/media/show-1?fileId=file-ep-2-sd");
		await starts("file-ep-2-sd", 300);
	});

	it("asks for an episode when the file is in none of them", async () => {
		serveShow();
		renderRoute("/media/show-1?fileId=gone");
		expect(
			await screen.findByText("Select an episode to play."),
		).toBeInTheDocument();
	});
});

describe("a link followed to the title already open", () => {
	it.each([
		["another episode", "episodeId=ep-2", "file-ep-2"],
		["another file", "episodeId=ep-1&fileId=file-ep-1-sd", "file-ep-1-sd"],
	])("opens %s in a new player, without playing it", async (_, link, file) => {
		serveShow();
		const { history } = renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		await playTo(50);

		act(() => history.push(`/media/show-1?${link}`));
		await waitFor(() =>
			expect(stage.props?.src).toBe(`${BASE_URL}/v1/files/${file}/stream`),
		);
		expect(player().autoPlay).toBe(false);
		expect(stage.mounts).toBe(2);
	});
});

describe("resuming", () => {
	it("starts where the server says the viewer stopped, in the version they watched", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)], stoppedAt(300, "sd"));
		renderRoute("/media/movie-1");
		await starts("sd", 300);
		expect(screen.getByText("Resuming from 5:00")).toBeInTheDocument();
	});

	it("starts again a title left in its credits", async () => {
		serveMovie([source("hd", 1080)], stoppedAt(960, "hd"));
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		expect(screen.queryByText(/Resuming from/)).not.toBeInTheDocument();
	});

	it("waits for the server's answer before trusting a cached position", async () => {
		serveMovie([source("hd", 1080)], stoppedAt(300, "hd"));
		const { queryClient, answer } = holdStoredPosition(20);
		renderRoute("/media/movie-1", { queryClient });

		await waitFor(() => expect(player().startTime).toBeNull());
		answer();
		await starts("hd", 300);
	});

	it("resumes in a version picked before the server has answered", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)], stoppedAt(300, "hd"));
		const positions = recordPositions();
		const { queryClient, answer } = holdStoredPosition(20);
		const user = userEvent.setup();
		renderRoute("/media/movie-1", { queryClient });
		await waitFor(() => expect(player().startTime).toBeNull());

		await user.selectOptions(screen.getByRole("combobox"), "sd");
		expect(player().src).toContain("/sd/");
		expect(player().startTime).toBeNull();
		expect(player().autoPlay).toBe(false);
		await element((controller) => controller.canPlay());
		answer();
		await starts("sd", 300);
		expect(stage.element.currentTime).toBe(300);
		expect(positions()).toEqual([]);
	});

	it.each([
		[
			"a retry",
			"hd",
			async () => {
				server.use(
					http.head(`${BASE_URL}/v1/files/:id/stream`, () =>
						HttpResponse.error(),
					),
				);
				await loseConnection();
				await userEvent.click(
					await screen.findByRole("button", { name: "Try again" }),
				);
			},
		],
		["a step down", "sd", () => raise((p) => p.onSustainedStall?.(() => {}))],
	])(
		"resumes after %s before the server has answered",
		async (_, fileId, act) => {
			serveMovie([source("hd", 1080), source("sd", 480)], stoppedAt(300, "hd"));
			const { queryClient, answer } = holdStoredPosition(20);
			renderRoute("/media/movie-1", { queryClient });
			await waitFor(() => expect(player().startTime).toBeNull());
			await elementPlaysTo(4);
			const { startKey } = player();

			await act();
			await waitFor(() => expect(player().startKey).not.toBe(startKey));
			expect(player().src).toContain(`/${fileId}/`);
			expect(player().startTime).toBeNull();
			expect(player().autoPlay).toBe(true);
			answer();
			await starts(fileId, 300);
		},
	);

	it.each([
		["plays", true],
		["stays paused", false],
	])(
		"%s in another part if so asked before the first picture",
		async (_, plays) => {
			serveMovie(
				[source("cd1", 480, { parts: parts({ cd1: 600, cd2: 600 }) })],
				stoppedAt(300, "cd2"),
			);
			const { queryClient, answer } = holdStoredPosition(20);
			renderRoute("/media/movie-1", { queryClient });
			await waitFor(() => expect(player().src).toContain("/cd1/"));
			await element((controller) => {
				controller.canPlay();
				controller.play();
				if (!plays) controller.pause();
			});
			answer();
			await starts("cd2", 300);
			expect(player().autoPlay).toBe(plays);
		},
	);

	it("starts over from the first part, without reporting where it was", async () => {
		const positions = recordPositions();
		serveMovie(
			[source("cd1", 480, { parts: parts({ cd1: 600, cd2: 600 }) })],
			stoppedAt(300, "cd2"),
		);
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("cd2", 300);

		await user.click(screen.getByRole("button", { name: "Start over" }));
		await starts("cd1", 0);
		expect(positions()).toEqual([]);
	});

	it("does not move a viewer when their own reports change the stored position", async () => {
		serveMovie([source("hd", 1080)]);
		server.use(
			http.put(`${BASE_URL}/v1/files/hd/progress`, () =>
				HttpResponse.json(stoppedAt(20, "hd")),
			),
		);
		const positions = recordPositions();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		const { startKey } = player();
		await playTo(20);
		await waitFor(() => expect(positions()).toEqual(["hd@20"]));
		await raise((p) => p.onPosition?.(40, 1_000, false));
		await waitFor(() => expect(positions()).toEqual(["hd@20", "hd@40"]));
		expect(player().startTime).toBe(0);
		expect(player().startKey).toBe(startKey);
	});
});

describe("changing version", () => {
	it("goes on from the same moment, playing if it was playing", async () => {
		const telemetry = recordTelemetry();
		serveMovie([source("hd", 1080), source("sd", 480)]);
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(123);

		await user.selectOptions(screen.getByRole("combobox"), "sd");
		await starts("sd", 123);
		expect(player().autoPlay).toBe(true);
		// The same player: another would leave fullscreen.
		expect(stage.mounts).toBe(1);

		await raise((p) => p.onStarted?.(null));
		await raise((p) => p.onPlayingChange?.(false));
		await waitFor(() =>
			expect(telemetry()).toEqual({
				starts: [
					{ file_id: "hd", audio_track_index: null },
					{ file_id: "sd", audio_track_index: null },
				],
				source_switches: [
					{ from_file_id: "hd", to_file_id: "sd", trigger: "manual" },
				],
			}),
		);
	});

	it("stays paused after starting the same file over", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)], stoppedAt(300, "hd"));
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 300);
		await elementPlaysTo(310);
		await user.click(screen.getByRole("button", { name: "Start over" }));
		await starts("hd", 0);
		await elementPlaysTo(5);
		await element((controller) => controller.pause());

		await user.selectOptions(screen.getByRole("combobox"), "sd");
		await starts("sd", 5);
		expect(player().autoPlay).toBe(false);
	});

	it("finds the moment in a version split into parts, and back", async () => {
		serveMovie(
			[
				source("whole", 1080, { duration_secs: 1_200 }),
				source("cd1", 480, { parts: parts({ cd1: 500, cd2: 700 }) }),
			],
			stoppedAt(800, "whole", 1_200),
		);
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("whole", 800);

		await user.selectOptions(screen.getByRole("combobox"), "cd1");
		await starts("cd2", 300);
		expect(player().autoPlay).toBe(false);
		await user.selectOptions(screen.getByRole("combobox"), "whole");
		await starts("whole", 800);
	});
});

describe("reporting progress", () => {
	it("reports the title's position on a pause, and once more as the page goes", async () => {
		const positions = recordPositions();
		serveMovie([source("hd", 1080)]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(10);
		await raise((p) => p.onPosition?.(12, 1_000, true));
		await raise((p) => p.onPosition?.(14, 1_000, false));
		window.dispatchEvent(new Event("pagehide"));
		await waitFor(() => expect(positions().at(-1)).toBe("hd@14"));
		expect(positions()[0]).toBe("hd@10");
	});

	it("resumes from a position the server never got", async () => {
		serveMovie([source("hd", 1080)], stoppedAt(300, "hd"));
		server.use(
			http.put(`${BASE_URL}/v1/files/:id/progress`, () => problem(503, "Down")),
		);
		const { unmount } = renderRoute("/media/movie-1");
		await starts("hd", 300);
		await playTo(450);
		await waitFor(() =>
			expect(localStorage.getItem("beam:progress-queue:user-1")).toContain(
				'"attempts":1',
			),
		);
		unmount();

		renderRoute("/media/movie-1");
		await starts("hd", 450);
	});
});

describe("a session refused while a title plays", () => {
	/** Play past the last position sent, then have the server refuse all. */
	async function playPastSession() {
		serveMovie([source("hd", 1080)]);
		const rendered = renderRoute("/media/movie-1");
		await starts("hd", 0);
		const positions = recordPositions();
		await playTo(10);
		await waitFor(() => expect(positions()).toEqual(["hd@10"]));
		await raise((p) => p.onPosition?.(14, 1_000, false));
		server.use(
			http.all(`${BASE_URL}/v1/*`, () => problem(401, "Session expired")),
		);
		return rendered;
	}

	const signInButton = () =>
		screen.findByRole("button", { name: "Sign in with SSO" });

	it("holds the newest position for their next sign-in", async () => {
		await playPastSession();
		await userEvent.click(screen.getByRole("button", { name: /^Mark/ }));

		await signInButton();
		expect(localStorage.getItem("beam:progress-queue:user-1")).toContain(
			'"positionSecs":14',
		);
	});

	it("does not bring back to the page someone who is signing out", async () => {
		const { getLocation } = await playPastSession();
		const signOutAsked = vi.fn();
		let answer = () => {};
		const answered = new Promise<void>((resolve) => {
			answer = resolve;
		});
		server.use(
			http.post(`${BASE_URL}/v1/logout`, async () => {
				signOutAsked();
				await answered;
				return problem(401, "Session expired");
			}),
		);
		await userEvent.click(screen.getByRole("button", { name: /logout/i }));

		// The last position was refused before the sign-out was asked for, and
		// that is no session ending under them.
		await waitFor(() => expect(signOutAsked).toHaveBeenCalled());
		await act(() => new Promise((resolve) => setImmediate(resolve)));
		expect(screen.getByTestId("video-player")).toBeInTheDocument();

		answer();
		await signInButton();
		expect(getLocation()).toBe("/login");
	});
});

describe("a connection that drops", () => {
	const answers = (answer: () => Response) =>
		server.use(http.head(`${BASE_URL}/v1/files/:id/stream`, answer));

	async function dropAt(secs: number, answer: () => Response) {
		serveMovie([source("hd", 1080), source("sd", 480)]);
		answers(answer);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(secs);
		await raise((p) => p.onError?.(2));
	}

	it("is ridden out in the same player, from the same moment", async () => {
		await dropAt(77, () => HttpResponse.error());
		expect(await screen.findByText("Reconnecting…")).toBeInTheDocument();
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();

		answers(() => new HttpResponse(null, { status: 200 }));
		window.dispatchEvent(new Event("online"));
		// The same address under another fragment, which loads it again.
		await waitFor(() =>
			expect(player().src).toBe(`${BASE_URL}/v1/files/hd/stream#1`),
		);
		expect(player().startTime).toBe(77);
		expect(player().autoPlay).toBe(true);
		expect(stage.mounts).toBe(1);

		await playTo(77);
		expect(screen.queryByText("Reconnecting…")).not.toBeInTheDocument();
	});

	it("leaves paused a film the viewer paused", async () => {
		await dropAt(77, () => HttpResponse.error());
		await screen.findByText("Reconnecting…");
		await raise((p) => p.onPlayingChange?.(false));
		answers(() => new HttpResponse(null, { status: 200 }));
		window.dispatchEvent(new Event("online"));
		await waitFor(() => expect(player().src).toContain("#1"));
		expect(player().startTime).toBe(77);
		expect(player().autoPlay).toBe(false);
		expect(screen.queryByText("Reconnecting…")).not.toBeInTheDocument();
	});

	it.each([
		["stays paused", false],
		["plays if it is played again", true],
	])(
		"comes back after a pause during the wait a seek began, and %s",
		async (_, playsAgain) => {
			serveMovie([source("hd", 1080)]);
			answers(() => HttpResponse.error());
			renderRoute("/media/movie-1");
			await starts("hd", 0);
			await elementPlaysTo(77);
			await element((controller) => {
				stage.element.currentTime = 500;
				controller.seeking();
				controller.stop();
			});
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			await element((controller) => controller.pause());
			expect(screen.getByText("Reconnecting…")).toBeInTheDocument();
			if (playsAgain) await element((controller) => controller.play());

			answers(() => new HttpResponse(null, { status: 200 }));
			window.dispatchEvent(new Event("online"));
			await waitFor(() => expect(player().src).toContain("#1"));
			expect(player().startTime).toBe(500);
			expect(player().autoPlay).toBe(playsAgain);
		},
	);

	describe.each([
		["stays paused", false],
		["plays if it is played again", true],
	])("paused before the first picture, %s", (_, playsAgain) => {
		/** The film just loaded plays by itself, no picture comes, and the
		 * viewer pauses it. It is loaded again once the server answers. */
		async function pauseBeforePicture(reloadedAs: string) {
			expect(player().autoPlay).toBe(true);
			answers(() => HttpResponse.error());
			await element((controller) => {
				controller.canPlay();
				controller.play();
			});
			// Asks the server at once, and not in a few seconds.
			window.dispatchEvent(new Event("online"));
			await screen.findByText("Reconnecting…");
			await element((controller) => controller.pause());
			if (playsAgain) await element((controller) => controller.play());

			await serverReturns();
			await waitFor(() => expect(player().src).toContain(reloadedAs));
			expect(player().autoPlay).toBe(playsAgain);
		}

		async function serverReturns() {
			answers(() => new HttpResponse(null, { status: 200 }));
			window.dispatchEvent(new Event("online"));
		}

		it("after a second failure", async () => {
			serveMovie([source("hd", 1080)]);
			answers(() => HttpResponse.error());
			renderRoute("/media/movie-1");
			await starts("hd", 0);
			await elementPlaysTo(77);
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			await serverReturns();
			await waitFor(() => expect(player().src).toContain("#1"));

			await pauseBeforePicture("/hd/stream#2");
			expect(player().startTime).toBe(77);
		});

		it("after a version switch", async () => {
			serveMovie([source("hd", 1080), source("sd", 480)]);
			renderRoute("/media/movie-1");
			await starts("hd", 0);
			await elementPlaysTo(77);
			await userEvent.selectOptions(screen.getByRole("combobox"), "sd");
			await starts("sd", 77);

			await pauseBeforePicture("/sd/stream#1");
			expect(player().startTime).toBe(77);
		});

		it("in the next episode", async () => {
			serveShow();
			renderRoute("/media/show-1?episodeId=ep-1");
			await starts("file-ep-1", 0);
			await elementPlaysTo(1_000);
			await element((controller) => controller.ended());
			await starts("file-ep-2", 0);
			// An element given another file is back at its beginning.
			stage.element.currentTime = 0;

			await pauseBeforePicture("/file-ep-2/stream#1");
		});
	});

	it("ends at once where the server refuses the viewer or the file", async () => {
		await dropAt(77, () => problem(403, "Forbidden"));
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"This file is no longer available to you.",
		);
		expect(player().src).not.toContain("#");
	});

	it("does not step down for an outage or for a slow device", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)]);
		answers(() => HttpResponse.error());
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(20);
		const excuse = vi.fn();
		await raise((p) => p.onWaitStarted?.(true));
		await raise((p) => p.onSustainedStall?.(excuse));
		await waitFor(() => expect(excuse).toHaveBeenCalledTimes(1));

		answers(() => new HttpResponse(null, { status: 200 }));
		// Twenty seconds of film are here, and it does not play.
		stage.element.currentTime = 20;
		await showBuffered(40);
		await raise((p) => p.onSustainedStall?.(excuse));
		await waitFor(() => expect(excuse).toHaveBeenCalledTimes(2));
		expect(player().src).toContain("/hd/");
	});

	it("is told of in a report that names nobody and nothing", async () => {
		serveMovie([source("hd", 1080, { edition: "Director's Cut" })]);
		answers(() => HttpResponse.error());
		// biome-ignore lint/suspicious/noDocumentCookie: what the report must not have.
		document.cookie = "beam_session=secret-cookie";
		renderRoute("/media/movie-1");
		const user = userEvent.setup();
		const copied = vi.spyOn(navigator.clipboard, "writeText");
		await starts("hd", 0);
		await playTo(77);
		await raise((p) => p.onWaitStarted?.(true));
		await raise((p) => p.onStall?.(1_500, true));
		await loseConnection();
		await user.click(screen.getByRole("button", { name: "Copy report" }));
		await screen.findByText(/^Stats copied/);

		const report = copied.mock.calls[0][0];
		expect(report).toContain("Video: H264 · 2160x1080 · 24 fps");
		expect(report).toContain("Speed needed: ");
		expect(report).toContain("Stalls: 1 (1.5 s): slow connection 1");
		expect(report).toContain("Stopped: server unreachable");
		const title = screen.getByRole("heading", { level: 1 }).textContent;
		for (const secret of [
			title,
			"Director's Cut",
			"movie-1",
			"/v1/",
			new URL(BASE_URL).host,
			"secret-cookie",
			"user-1",
		]) {
			expect(report).not.toContain(secret);
		}
	});
});

describe("the speed of the link", () => {
	/** The server's probe arrives at about `mbps`, by the page's own clock. */
	function linkAt(mbps: number) {
		const PIECE = 16 * 1024;
		const asked = vi.fn();
		let now = performance.now();
		const wait = (ms: number) => {
			now += ms;
		};
		vi.spyOn(performance, "now").mockImplementation(() => now);
		server.use(
			http.get(`${BASE_URL}/v1/link-probe`, ({ request }) => {
				const bytes = Number(new URL(request.url).searchParams.get("bytes"));
				asked(bytes);
				let left = bytes / PIECE;
				const body = new ReadableStream({
					pull(controller) {
						if (left === 0) return controller.close();
						left -= 1;
						now += (PIECE * 8) / (mbps * 1_000);
						controller.enqueue(new Uint8Array(PIECE));
					},
				});
				return new HttpResponse(body, {
					headers: { "content-type": "application/octet-stream" },
				});
			}),
		);
		return Object.assign(asked, { wait });
	}

	/** An hour of `mbps`: it needs a quarter more. */
	const rated = (fileId: string, height: number, mbps: number) =>
		source(fileId, height, {
			duration_secs: 3_600,
			size_bytes: (mbps * 1_000_000 * 3_600) / 8,
		});
	const VERSIONS = [
		rated("uhd", 2160, 40),
		rated("hd", 1080, 8),
		rated("sd", 480, 2),
	];

	it("starts the best version it carries, and says what each needs", async () => {
		linkAt(20);
		serveMovie(VERSIONS, stoppedAt(300, "uhd"));
		renderRoute("/media/movie-1?fileId=uhd");
		await starts("hd", 300);
		expect(screen.getByText(/^Your connection: \d+\.\d Mbps$/)).toBeVisible();
		expect(
			screen.getByRole("option", { name: /^4K .* Needs 50\.0 Mbps$/ }),
		).toBeEnabled();
	});

	it("still counts for the next episode after a long one, unmeasured", async () => {
		const link = linkAt(20);
		serveShow();
		server.use(
			http.get(`${BASE_URL}/v1/media/:id/sources`, ({ params }) =>
				HttpResponse.json(
					factory.connection([
						rated(`${params.id}-uhd`, 2160, 40),
						rated(`${params.id}-hd`, 1080, 8),
					]),
				),
			),
		);
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("ep-1-hd", 0);
		await playTo(900);
		const asked = link.mock.calls.length;

		link.wait(45 * 60_000);
		await raise((p) => p.onEnded?.(1_000));
		await starts("ep-2-hd", 0);
		expect(link).toHaveBeenCalledTimes(asked);
	});

	it("starts the lightest and says so when it carries none", async () => {
		linkAt(0.5);
		serveMovie(VERSIONS);
		renderRoute("/media/movie-1");
		await starts("sd", 0);
		expect(
			screen.getByText(/No version fits it, so playback may stop to load/),
		).toBeVisible();
	});

	it("never changes a version the viewer picked", async () => {
		linkAt(20);
		serveMovie(VERSIONS);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await userEvent.selectOptions(
			screen.getByRole("combobox", { name: "Version" }),
			"uhd",
		);
		await starts("uhd", 0);
	});

	it("is not measured where there is nothing to choose", async () => {
		const asked = linkAt(20);
		serveMovie([VERSIONS[0]]);
		renderRoute("/media/movie-1");
		await starts("uhd", 0);
		expect(asked).not.toHaveBeenCalled();
	});

	it("is not measured on a metered connection until the viewer allows it", async () => {
		Object.defineProperty(navigator, "connection", {
			value: { type: "cellular", saveData: false },
			configurable: true,
		});
		onTestFinished(() => {
			Reflect.deleteProperty(navigator, "connection");
		});
		const asked = linkAt(20);
		serveMovie(VERSIONS);
		renderRoute("/media/movie-1");
		await starts("uhd", 0);
		expect(asked).not.toHaveBeenCalled();

		await userEvent.click(
			await screen.findByRole("button", { name: /^Measure connection speed/ }),
		);
		await starts("hd", 0);
		expect(asked).toHaveBeenCalled();
	});

	it("asks a slow link for little, and a fast one for more", async () => {
		const slow = linkAt(1);
		serveMovie(VERSIONS);
		renderRoute("/media/movie-1");
		await starts("sd", 0);
		expect(slow.mock.calls).toEqual([[256 * 1024]]);

		forgetLinkSpeeds();
		cleanup();
		const fast = linkAt(200);
		renderRoute("/media/movie-1");
		await starts("uhd", 0);
		const sizes = fast.mock.calls.map(([bytes]) => bytes);
		expect(sizes).toHaveLength(3);
		expect(sizes.reduce((sum, bytes) => sum + bytes)).toBeLessThan(4_000_000);
	});
});

describe("sustained stalls", () => {
	async function stallAtHd() {
		serveMovie([source("uhd", 2160), source("hd", 1080), source("sd", 480)]);
		vi.spyOn(window.screen, "height", "get").mockReturnValue(1080);
		renderRoute("/media/movie-1?fileId=uhd");
		await starts("uhd", 0);
		await playTo(200);
		await raise((p) => p.onSustainedStall?.(() => {}));
		await starts("hd", 200);
	}

	it("steps down to the best lighter version, says so, and undoes it for good", async () => {
		const telemetry = recordTelemetry();
		const user = userEvent.setup();
		await stallAtHd();
		const notice = await screen.findByText(
			"Switched to 1080p because playback kept stalling",
		);
		expect(notice).toBeInTheDocument();
		expect(player().autoPlay).toBe(true);

		await user.click(screen.getByRole("button", { name: "Undo" }));
		await starts("uhd", 200);
		expect(notice).not.toBeInTheDocument();

		// The viewer has said which version they want.
		await raise((p) => p.onStarted?.(null));
		await raise((p) => p.onSustainedStall?.(() => {}));
		expect(player().src).toContain("/uhd/");

		await raise((p) => p.onPlayingChange?.(false));
		await waitFor(() =>
			expect(telemetry().source_switches).toEqual([
				{ from_file_id: "uhd", to_file_id: "hd", trigger: "auto" },
				{ from_file_id: "hd", to_file_id: "uhd", trigger: "manual" },
			]),
		);
	});

	it("leaves alone a version the viewer picked", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)]);
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await user.selectOptions(screen.getByRole("combobox"), "sd");
		await user.selectOptions(screen.getByRole("combobox"), "hd");
		await playTo(20);
		await raise((p) => p.onSustainedStall?.(() => {}));
		expect(player().src).toContain("/hd/");
	});

	it("reports each stall's length", async () => {
		const telemetry = recordTelemetry();
		serveMovie([source("hd", 1080)]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(20);
		await raise((p) => p.onStall?.(1_250, true));
		await raise((p) => p.onPlayingChange?.(false));
		await waitFor(() =>
			expect(telemetry().rebuffers).toEqual([
				{ file_id: "hd", duration_ms: 1_250 },
			]),
		);
	});

	it("adds up a file's stalls in the stats, until another file plays", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)]);
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await user.click(screen.getByRole("button", { name: "Stats for nerds" }));
		const row = () =>
			within(screen.getByRole("region", { name: "Stats for nerds" })).getByText(
				"Stalls",
			).nextElementSibling;
		expect(row()).toHaveTextContent(/^0$/);

		await playTo(20);
		await raise((p) => p.onStall?.(1_250, true));
		await raise((p) => p.onStall?.(2_150, true));
		expect(row()).toHaveTextContent("2 (3.4 s)");

		// The same file, loaded again.
		server.use(
			http.head(`${BASE_URL}/v1/files/:id/stream`, () => HttpResponse.error()),
		);
		await loseConnection();
		await user.click(await screen.findByRole("button", { name: "Try again" }));
		await starts("hd", 20);
		expect(row()).toHaveTextContent("2 (3.4 s)");

		await user.selectOptions(screen.getByRole("combobox"), "sd");
		await starts("sd", 20);
		expect(row()).toHaveTextContent(/^0$/);
	});
});

describe("failures", () => {
	function streamAnswers(answer: Parameters<typeof http.head>[1]) {
		server.use(http.head(`${BASE_URL}/v1/files/:id/stream`, answer));
	}

	it("offers another try from the same moment when the connection is lost", async () => {
		const telemetry = recordTelemetry();
		serveMovie([source("hd", 1080), source("sd", 480)]);
		streamAnswers(() => HttpResponse.error());
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(77);
		await loseConnection();

		const alert = await screen.findByRole("alert");
		expect(alert).toHaveTextContent("Lost the connection to the server.");
		expect(within(alert).queryByText(/instead/)).not.toBeInTheDocument();
		await user.click(within(alert).getByRole("button", { name: "Try again" }));

		await starts("hd", 77);
		expect(player().autoPlay).toBe(true);
		// The same file is only loaded again by another element.
		expect(stage.mounts).toBe(2);
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();
		// It had already started, so this was no failure to start.
		await raise((p) => p.onPlayingChange?.(false));
		await waitFor(() => expect(telemetry().starts).toHaveLength(1));
		expect(telemetry().start_failures).toBeUndefined();
	});

	it("offers another version of a file it cannot decode, until none is left", async () => {
		const telemetry = recordTelemetry();
		serveMovie([source("hd", 1080), source("sd", 480)]);
		streamAnswers(() => new HttpResponse(null, { status: 200 }));
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await raise((p) => p.onError?.(4));

		expect(await screen.findByRole("alert")).toHaveTextContent(
			"This browser cannot play this file.",
		);
		await user.click(
			screen.getByRole("button", { name: "Play 480p · H264 instead" }),
		);
		await starts("sd", 0);
		await raise((p) => p.onError?.(4));
		expect(await screen.findByRole("alert")).toBeInTheDocument();
		expect(
			screen.queryByRole("button", { name: /instead/ }),
		).not.toBeInTheDocument();
		await waitFor(() =>
			expect(telemetry().start_failures).toEqual([
				{ file_id: "hd", reason: "other", stage: "playback" },
				{ file_id: "sd", reason: "other", stage: "playback" },
			]),
		);
	});

	it("says a file is gone, with nothing to retry", async () => {
		serveMovie([source("hd", 1080)]);
		streamAnswers(() => problem(404, "Gone"));
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await raise((p) => p.onError?.(4));
		const alert = await screen.findByRole("alert");
		expect(alert).toHaveTextContent("This file is no longer available to you.");
		expect(within(alert).queryByRole("button")).not.toBeInTheDocument();
	});

	it("says an administrator stopped the stream, with nothing to press", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)]);
		streamAnswers(() => problem(409, "Stopped"));
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await raise((p) => p.onError?.(4));
		const alert = await screen.findByRole("alert");
		expect(alert).toHaveTextContent("An administrator stopped this stream.");
		expect(within(alert).queryByRole("button")).not.toBeInTheDocument();
	});

	it("sends an expired session to sign in, and back to the same episode", async () => {
		serveShow();
		streamAnswers(() => problem(401, "No session"));
		const { getLocation } = renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		server.use(meUnauthenticatedHandler);
		await raise((p) => p.onError?.(4));

		await screen.findByRole("button", { name: "Sign in with SSO" });
		const url = new URL(getLocation(), BASE_URL);
		expect(url.searchParams.get("redirect")).toBe(
			"/media/show-1?episodeId=ep-1",
		);
	});

	it("ignores a failure the viewer has already moved on from", async () => {
		serveMovie([source("hd", 1080), source("sd", 480)]);
		let answer = () => {};
		const answered = new Promise<void>((resolve) => {
			answer = resolve;
		});
		const asked = vi.fn();
		server.use(
			http.head(`${BASE_URL}/v1/files/:id/stream`, async () => {
				asked();
				await answered;
				return new HttpResponse(null, { status: 404 });
			}),
		);
		const user = userEvent.setup();
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await raise((p) => p.onError?.(4));
		await waitFor(() => expect(asked).toHaveBeenCalled());
		await user.selectOptions(screen.getByRole("combobox"), "sd");
		await starts("sd", 0);
		await act(async () => answer());
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();
	});

	it("reports a title nothing here can play as a failure to start", async () => {
		const telemetry = recordTelemetry();
		serveMovie([source("disc", 480, { disc_structure: "dvd" })]);
		renderRoute("/media/movie-1");
		await screen.findByText("This title can't play in this browser");
		await waitFor(() =>
			expect(telemetry().start_failures).toEqual([
				{ file_id: "disc", reason: "container", stage: "preflight" },
			]),
		);
	});
});

describe("the next episode", () => {
	describe("made ready as this one ends", () => {
		/** The current episode is all here, for the page to see. */
		async function openPilot(bufferedTo = 1_000) {
			serveShow();
			const read = vi.fn();
			const requests = recordRequests();
			server.use(
				http.get(`${BASE_URL}/v1/files/:id/stream`, ({ params, request }) => {
					read(params.id, request.headers.get("range"));
					return new HttpResponse(new Uint8Array(8), { status: 206 });
				}),
			);
			renderRoute("/media/show-1?episodeId=ep-1");
			await starts("file-ep-1", 0);
			await playTo(10);
			await showBuffered(bufferedTo);
			return { read, requests };
		}
		const reach = async (secs: number) => {
			stage.element.currentTime = secs;
			await raise((p) => p.onPosition?.(secs, 1_000, false));
		};

		it("is chosen and its opening read, with nothing reported of it", async () => {
			const { read, requests } = await openPilot();
			await reach(500);
			expect(requests.matching("GET", "/v1/media/ep-2/sources")).toEqual([]);

			await reach(900);
			await reach(901);
			await waitFor(() =>
				expect(read.mock.calls).toEqual([["file-ep-2", "bytes=0-4194303"]]),
			);
			const reported = requests
				.all()
				.filter(({ method }) => method === "PUT" || method === "POST");
			await waitFor(() =>
				expect(JSON.stringify(reported)).toContain("file-ep-1"),
			);
			expect(JSON.stringify(reported)).not.toContain("ep-2");
		});

		it("is only chosen while this one is still being read", async () => {
			const { read, requests } = await openPilot(950);
			await reach(900);
			await waitFor(() =>
				expect(requests.matching("GET", "/v1/media/ep-2/sources")).toHaveLength(
					1,
				),
			);
			expect(read).not.toHaveBeenCalled();
		});

		it("is left alone where autoplay is off", async () => {
			const { requests } = await openPilot();
			await userEvent.click(
				screen.getByRole("checkbox", { name: "Autoplay next episode" }),
			);
			await reach(900);
			expect(requests.matching("GET", "/v1/media/ep-2/sources")).toEqual([]);
		});
	});

	async function finishPilot() {
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		await playTo(900);
		await raise((p) => p.onPlayingChange?.(false));
		await raise((p) => p.onEnded?.(1_000));
	}

	it("plays by itself in the same player, with what the viewer set", async () => {
		const positions = recordPositions();
		serveShow({ "ep-2": stoppedAt(120, "file-ep-2") });
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		const { preferences } = player();
		await playTo(900);
		await raise((p) => p.onPlayingChange?.(false));
		await raise((p) => p.onEnded?.(1_000));

		await starts("file-ep-2", 120);
		expect(player().autoPlay).toBe(true);
		expect(player().preferences).toBe(preferences);
		expect(stage.mounts).toBe(1);
		await waitFor(() =>
			expect(positions()).toEqual(["file-ep-1@900", "file-ep-1@1000"]),
		);
	});

	it("takes the episode list with it into another season", async () => {
		serveShow({}, { isSeasonEach: true });
		await finishPilot();
		await starts("file-ep-2", 0);
		expect(screen.getByRole("combobox", { name: "Season" })).toHaveDisplayValue(
			"Season 2",
		);
	});

	it("waits to be asked once autoplay is off, and remembers that", async () => {
		serveShow();
		const user = userEvent.setup();
		const { unmount } = renderRoute("/media/show-1?episodeId=ep-1");
		await user.click(
			await screen.findByRole("checkbox", { name: "Autoplay next episode" }),
		);
		unmount();

		await finishPilot();
		expect(player().src).toContain("/file-ep-1/");
		const prompt = await screen.findByRole("status");
		expect(prompt).toHaveTextContent("Up next: 2. Second");
		await user.click(within(prompt).getByRole("button", { name: "Play next" }));
		await starts("file-ep-2", 0);
		expect(player().autoPlay).toBe(true);
		expect(screen.queryByRole("status")).not.toBeInTheDocument();
	});

	it("stops offering it when the ended episode is played again", async () => {
		serveShow();
		const user = userEvent.setup();
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		await user.click(
			screen.getByRole("checkbox", { name: "Autoplay next episode" }),
		);
		await elementPlaysTo(1_000);
		await element((controller) => controller.ended());
		expect(await screen.findByRole("status")).toHaveTextContent("Up next");
		await elementPlaysTo(1);
		expect(screen.queryByRole("status")).not.toBeInTheDocument();
	});

	it.each([
		[
			"a version change",
			() =>
				userEvent.selectOptions(screen.getByRole("combobox"), "file-ep-2-sd"),
		],
		["a step down", () => raise((p) => p.onSustainedStall?.(() => {}))],
	])(
		"goes on playing through %s when it was picked mid-play",
		async (_, change) => {
			serveShow();
			renderRoute("/media/show-1?episodeId=ep-1");
			await starts("file-ep-1", 0);
			// Its versions are known already, so the same player goes on to it.
			await userEvent.click(screen.getByRole("button", { name: /Second/ }));
			await starts("file-ep-2", 0);
			await userEvent.click(screen.getByRole("button", { name: /Pilot/ }));
			await starts("file-ep-1", 0);
			const { mounts } = stage;
			await elementPlaysTo(50);
			await userEvent.click(screen.getByRole("button", { name: /Second/ }));
			await starts("file-ep-2", 0);
			expect(stage.mounts).toBe(mounts);
			stage.element.currentTime = 0;
			await elementPlaysTo(30);

			await change();
			await starts("file-ep-2-sd", 30);
			expect(player().autoPlay).toBe(true);
		},
	);

	it("does not play by itself an episode the viewer only selected, and keeps the place in the one left", async () => {
		const positions = recordPositions();
		serveShow();
		const user = userEvent.setup();
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		await playTo(50);
		await raise((p) => p.onPosition?.(58, 1_000, false));
		await user.click(screen.getByRole("button", { name: /Second/ }));
		await starts("file-ep-2", 0);
		expect(player().autoPlay).toBe(false);
		await waitFor(() =>
			expect(positions()).toEqual(["file-ep-1@50", "file-ep-1@58"]),
		);
	});
});

const marked = (
	fileId: string,
	markers: components["schemas"]["PlaybackMarker"][],
	durations: Record<string, number> = { [fileId]: 1_000 },
) =>
	source(fileId, 1080, {
		parts: parts(durations).map((part) => ({
			...part,
			...(part.file_id === fileId && { markers }),
		})),
	});

describe("skipping", () => {
	const INTRO = { kind: "intro", start_ms: 10_000, end_ms: 40_000 } as const;
	const CREDITS = {
		kind: "credits",
		start_ms: 900_000,
		end_ms: 999_000,
	} as const;

	/** Serve the show with markers in its first episode. */
	function serveMarkedPilot(
		markers: components["schemas"]["PlaybackMarker"][],
	) {
		serveShow();
		server.use(
			http.get(`${BASE_URL}/v1/media/ep-1/sources`, () =>
				HttpResponse.json(factory.connection([marked("file-ep-1", markers)])),
			),
		);
	}

	it("lands at the end of the span, plays on, and reports that position", async () => {
		const positions = recordPositions();
		serveMovie([marked("hd", [INTRO])]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(9);
		expect(screen.queryByRole("button", { name: /^Skip/ })).toBeNull();
		await playTo(12);
		await userEvent.click(
			await screen.findByRole("button", { name: "Skip intro" }),
		);

		await starts("hd", 40);
		expect(player().autoPlay).toBe(true);
		expect(screen.queryByRole("button", { name: /^Skip/ })).toBeNull();
		await waitFor(() => expect(positions().at(-1)).toBe("hd@40"));
	});

	it("does by itself what the viewer's settings say, but not to a part they went to", async () => {
		localStorage.setItem("beam:skip", '{"intro":"automatic"}');
		serveMovie([marked("hd", [INTRO])]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(10);
		await starts("hd", 40);

		await raise((p) => p.onPosition?.(20, 1_000, true));
		await playTo(20.5);
		expect(
			await screen.findByRole("button", { name: "Skip intro" }),
		).toBeVisible();
		expect(player().startTime).toBe(40);
	});

	it("resumes in the middle of an intro instead of skipping it", async () => {
		localStorage.setItem("beam:skip", '{"intro":"automatic"}');
		serveMovie([marked("hd", [INTRO])], stoppedAt(20, "hd"));
		renderRoute("/media/movie-1");
		await starts("hd", 20);
		await playTo(20.2);
		expect(
			await screen.findByRole("button", { name: "Skip intro" }),
		).toBeVisible();
		expect(player().startTime).toBe(20);
	});

	it("offers the next episode in the credits, with this one watched", async () => {
		const positions = recordPositions();
		serveMarkedPilot([CREDITS]);
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		await playTo(905);
		await userEvent.click(
			await screen.findByRole("button", { name: "Next episode" }),
		);
		await starts("file-ep-2", 0);
		expect(player().autoPlay).toBe(true);
		await waitFor(() => expect(positions()).toContain("file-ep-1@1000"));
	});

	it.each([
		["on the end", 1_000],
		["a moment short of it", 999.9],
	])(
		"skips the credits once with autoplay off, landing %s, and asks about the next episode",
		async (_, landed) => {
			localStorage.setItem("beam:skip", '{"credits":"automatic"}');
			const positions = recordPositions();
			serveMarkedPilot([{ ...CREDITS, end_ms: 1_000_000 }]);
			renderRoute("/media/show-1?episodeId=ep-1");
			await starts("file-ep-1", 0);
			await userEvent.click(
				screen.getByRole("checkbox", { name: "Autoplay next episode" }),
			);
			await elementPlaysTo(905);
			await starts("file-ep-1", 1_000);
			expect(stage.element.currentTime).toBe(1_000);
			const { startKey } = player();

			stage.element.currentTime = landed;
			await element((controller) => controller.seeked());
			await element((controller) => controller.timeUpdate());
			await element((controller) => controller.timeUpdate());
			expect(player().startKey).toBe(startKey);
			expect(screen.queryByRole("status")).not.toBeInTheDocument();
			await element((controller) => controller.ended());
			await userEvent.click(
				within(await screen.findByRole("status")).getByRole("button", {
					name: "Dismiss",
				}),
			);
			await element((controller) => controller.timeUpdate());

			expect(screen.queryByRole("status")).not.toBeInTheDocument();
			expect(player().src).toContain("/file-ep-1/");
			expect(player().startKey).toBe(startKey);
			await waitFor(() => expect(positions().at(-1)).toBe("file-ep-1@1000"));
		},
	);

	it("skips a movie's credits to its end, there being nothing after them", async () => {
		serveMovie([marked("hd", [CREDITS])]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(905);
		await userEvent.click(
			await screen.findByRole("button", { name: "Skip credits" }),
		);
		await starts("hd", 999);
	});

	it("goes on to the next part from a span that ends the one before", async () => {
		serveMovie([
			marked("disc-1", [CREDITS], { "disc-1": 1_000, "disc-2": 500 }),
		]);
		renderRoute("/media/movie-1");
		await starts("disc-1", 0);
		await playTo(905);
		await userEvent.click(
			await screen.findByRole("button", { name: "Skip credits" }),
		);
		await starts("disc-2", 0);
	});
});

describe("handing a film over", () => {
	const HOUR = 3_600_000;

	/** The browser's device picker, and what it was shown. */
	class FakeRemote extends EventTarget {
		state: RemotePlaybackState = "disconnected";
		/** The address the element had each time the picker opened. */
		readonly offered: string[] = [];
		refusal: string | null = null;
		async prompt() {
			this.offered.push(player().src);
			if (this.refusal) throw new DOMException("", this.refusal);
			this.state = "connected";
			this.dispatchEvent(new Event("connect"));
		}
	}

	let remote: FakeRemote;
	let video: HTMLVideoElement;
	let expiresAt: () => number;

	/** The address that opens `fileId` for whoever holds its nth grant. */
	const granted = (fileId: string, nth: number) =>
		`${BASE_URL}/v1/files/${fileId}/stream?grant=grant-${nth}`;

	beforeEach(() => {
		remote = new FakeRemote();
		Object.defineProperty(HTMLMediaElement.prototype, "remote", {
			configurable: true,
			get: () => remote,
		});
		Object.defineProperty(navigator, "userActivation", {
			configurable: true,
			value: { isActive: true },
		});
		video = document.createElement("video");
		expiresAt = () => Date.now() + 4 * HOUR;
		let issued = 0;
		server.use(
			http.post(`${BASE_URL}/v1/files/:fileId/grant`, ({ params }) => {
				issued += 1;
				const path = `/v1/files/${params.fileId}`;
				return HttpResponse.json({
					stream_url: `${path}/stream?grant=grant-${issued}`,
					download_url: `${path}/download?grant=grant-${issued}`,
					expires_at: new Date(expiresAt()).toISOString(),
				});
			}),
		);
	});

	afterEach(() => {
		vi.useRealTimers();
		vi.unstubAllGlobals();
		Reflect.deleteProperty(HTMLMediaElement.prototype, "remote");
		Reflect.deleteProperty(navigator, "userActivation");
	});

	const castable = (
		fileId: string,
		overrides: Partial<MediaSource> = {},
	): MediaSource =>
		source(fileId, 720, { container_format: "mov,mp4", ...overrides });

	const isGiven = (url: string) =>
		waitFor(() => expect(player().src).toBe(url));

	/** Press Cast, and let the element read what it was given. */
	async function cast(url: string) {
		await raise((p) => p.onVideo?.(video));
		await userEvent.click(await screen.findByRole("button", { name: "Cast" }));
		await isGiven(url);
		await act(async () => {
			video.dispatchEvent(new Event("loadedmetadata"));
		});
	}

	it("shows a receiver only a grant's address, from the moment playing", async () => {
		const positions = recordPositions();
		serveMovie([castable("hd")]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(100);
		await cast(granted("hd", 1));

		expect(remote.offered).toEqual([granted("hd", 1)]);
		expect(player().startTime).toBe(100);
		expect(player().autoPlay).toBe(true);
		expect(
			await screen.findByRole("button", { name: "Casting" }),
		).toBeEnabled();
		await playTo(130);
		await waitFor(() => expect(positions()).toContain("hd@130"));

		await act(async () => {
			remote.state = "disconnected";
			remote.dispatchEvent(new Event("disconnect"));
		});
		await starts("hd", 130);
		expect(screen.getByRole("button", { name: "Cast" })).toBeEnabled();
	});

	it("casts another version where the receiver could not play this one", async () => {
		serveMovie([
			castable("hevc", {
				video_tracks: [{ ...source("x", 720).video_tracks[0], codec: "hevc" }],
			}),
			castable("h264"),
		]);
		renderRoute("/media/movie-1");
		await starts("hevc", 0);
		await playTo(100);
		await cast(granted("h264", 1));
		expect(remote.offered).toEqual([granted("h264", 1)]);
		expect(player().startTime).toBe(100);
	});

	it("does not offer to cast what no receiver plays", async () => {
		serveMovie([source("mkv", 720, { container_format: "matroska,webm" })]);
		renderRoute("/media/movie-1");
		await screen.findByRole("button", { name: "Open in another player" });
		expect(screen.queryByRole("button", { name: "Cast" })).toBeNull();
	});

	it("replaces a grant that runs out mid-film, and plays on", async () => {
		serveMovie([castable("hd")]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(100);
		vi.useFakeTimers({
			shouldAdvanceTime: true,
			toFake: ["setTimeout", "clearTimeout", "Date"],
		});
		await cast(granted("hd", 1));
		await playTo(200);
		await act(async () => {
			await vi.advanceTimersByTimeAsync(3 * HOUR);
		});
		expect(player().src).toBe(granted("hd", 1));
		await act(async () => {
			await vi.advanceTimersByTimeAsync(HOUR / 2);
		});
		await isGiven(granted("hd", 2));
		expect(player().startTime).toBe(200);
		expect(player().autoPlay).toBe(true);
		expect(screen.getByRole("button", { name: "Casting" })).toBeEnabled();
	});

	it("asks again a minute later where a grant could not be replaced, and plays on", async () => {
		serveMovie([castable("hd")]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(100);
		vi.useFakeTimers({
			shouldAdvanceTime: true,
			toFake: ["setTimeout", "clearTimeout", "Date"],
		});
		await cast(granted("hd", 1));
		let refused = 0;
		server.use(
			http.post(
				`${BASE_URL}/v1/files/:fileId/grant`,
				() => {
					refused += 1;
					return problem(503, "The database is away");
				},
				{ once: true },
			),
		);
		await act(async () => {
			await vi.advanceTimersByTimeAsync(3.5 * HOUR);
		});
		await waitFor(() => expect(refused).toBe(1));
		await playTo(200);
		expect(player().src).toBe(granted("hd", 1));
		expect(screen.getByRole("button", { name: "Casting" })).toBeEnabled();

		await act(async () => {
			await vi.advanceTimersByTimeAsync(60_000);
		});
		await isGiven(granted("hd", 2));
		expect(player().startTime).toBe(200);
		expect(screen.getByRole("button", { name: "Casting" })).toBeEnabled();
	});

	it("asks for another press when loading the film outlasted the first", async () => {
		Object.defineProperty(navigator, "userActivation", {
			configurable: true,
			value: { isActive: false },
		});
		serveMovie([castable("hd")]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(100);
		await cast(granted("hd", 1));
		expect(remote.offered).toEqual([]);

		await userEvent.click(
			await screen.findByRole("button", { name: "Choose a device" }),
		);
		expect(remote.offered).toEqual([granted("hd", 1)]);
		expect(
			await screen.findByRole("button", { name: "Casting" }),
		).toBeEnabled();
	});

	it("gives the next episode a grant of its own, and nothing before it", async () => {
		serveShow();
		server.use(
			http.get(`${BASE_URL}/v1/media/:id/sources`, ({ params }) =>
				HttpResponse.json(factory.connection([castable(`file-${params.id}`)])),
			),
		);
		renderRoute("/media/show-1?episodeId=ep-1");
		await starts("file-ep-1", 0);
		await playTo(900);
		await cast(granted("file-ep-1", 1));
		const given = new Set<string>();
		const watched = setInterval(() => given.add(player().src), 1);
		await playTo(990);
		await raise((p) => p.onEnded?.(1_000));
		await isGiven(granted("file-ep-2", 2));
		clearInterval(watched);
		expect([...given].filter((src) => !src.includes("grant="))).toEqual([]);
	});

	it("stops where the server refuses a grant, and says why", async () => {
		server.use(
			http.post(`${BASE_URL}/v1/files/:fileId/grant`, () =>
				problem(403, "Streaming is off for this account"),
			),
		);
		serveMovie([castable("hd")]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await raise((p) => p.onVideo?.(video));
		await userEvent.click(await screen.findByRole("button", { name: "Cast" }));
		expect(await screen.findByRole("status")).toHaveTextContent(
			"The server gave no link to this file",
		);
		expect(remote.offered).toEqual([]);
		expect(player().src).toBe(`${BASE_URL}/v1/files/hd/stream`);
	});

	it("says when no device was found, and plays on here", async () => {
		remote.refusal = "NotFoundError";
		serveMovie([castable("hd")]);
		renderRoute("/media/movie-1");
		await starts("hd", 0);
		await playTo(100);
		await cast(granted("hd", 1));
		expect(
			await screen.findByText("No device to cast to was found."),
		).toBeVisible();
		await starts("hd", 100);
	});

	it("puts only grants in the playlist another player opens, one for each part", async () => {
		const files: Blob[] = [];
		vi.stubGlobal(
			"URL",
			Object.assign(class extends URL {}, {
				createObjectURL: (file: Blob) => {
					files.push(file);
					return "blob:playlist";
				},
				revokeObjectURL: () => {},
			}),
		);
		vi.spyOn(HTMLAnchorElement.prototype, "click").mockReturnValue();
		serveMovie([
			source("disc-1", 1080, {
				parts: parts({ "disc-1": 1_000, "disc-2": 500 }),
			}),
		]);
		renderRoute("/media/movie-1");
		await userEvent.click(
			await screen.findByRole("button", { name: "Open in another player" }),
		);
		await waitFor(() => expect(files).toHaveLength(1));
		const text = await new Promise((resolve) => {
			const reader = new FileReader();
			reader.onload = () => resolve(reader.result);
			reader.readAsText(files[0]);
		});
		expect(
			String(text)
				.split("\n")
				.filter((line) => line && !line.startsWith("#"))
				.map((line) => line.replace(/grant-\d$/, "grant")),
		).toEqual([
			`${BASE_URL}/v1/files/disc-1/stream?grant=grant`,
			`${BASE_URL}/v1/files/disc-2/stream?grant=grant`,
		]);
	});
});
