import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import type { VideoPlayerProps } from "@/components/VideoPlayer";
import { forgetLinkSpeeds } from "@/lib/linkSpeed";
import { FakeEventSource, stubEventSource } from "@/test/eventSource";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

// Watching together as a page: what it asks before it joins, what it sends, and
// what it does to the media element and when. Vidstack needs a real element,
// which jsdom lacks, so a stand-in gives the page one whose state a test sets.
// The rules of following a room are `lib/watchTogether.test.ts`'s.
const stage = vi.hoisted(() => ({ props: null as VideoPlayerProps | null }));

vi.mock("@/components/VideoPlayer", async () => {
	const { useEffect } = await import("react");
	return {
		VideoPlayer: (props: VideoPlayerProps) => {
			useEffect(() => {
				stage.props = props;
			});
			return <div data-testid="video-player">{props.children}</div>;
		},
	};
});

type Schemas = components["schemas"];
type WatchRoom = Schemas["WatchRoom"];

const ROOM = "77777777-7777-4777-8777-777777777777";
const ME = "88888888-8888-4888-8888-888888888888";
const HOST = "99999999-9999-4999-8999-999999999999";
const PLACE = `/v1/watch-rooms/${ROOM}/participants/${ME}`;

function room(overrides: Partial<WatchRoom> = {}): WatchRoom {
	return {
		id: ROOM,
		title_id: "movie-1",
		media_id: "movie-1",
		revision: 1,
		settings: { controls: "everyone", on_stall: "wait" },
		is_playing: false,
		is_waiting: false,
		position_secs: 0,
		as_of_ms: 0,
		clock_ms: 0,
		participants: [
			{ id: HOST, name: "Ana", is_host: true },
			{ id: ME, name: "Ben", is_host: false },
		].map((p) => ({ ...p, is_connected: true, is_stalled: false })),
		...overrides,
	};
}

/** A room as its host, who is this viewer, sees it. */
const hosted = (): Partial<WatchRoom> => ({
	participants: room().participants.map((p) => ({
		...p,
		is_host: p.id === ME,
	})),
});

const source = (
	file_id: string,
	height: number,
	markers: Schemas["PlaybackMarker"][] = [],
) =>
	factory.mediaSource({
		file_id,
		video_tracks: [{ index: 0, codec: "h264", width: height * 2, height }],
		parts: [
			{
				file_id,
				part_number: 1,
				size_bytes: 512,
				duration_secs: 1_000,
				subtitle_tracks: [],
				markers,
				stream_url: `/v1/files/${file_id}/stream`,
				download_url: `/v1/files/${file_id}/download`,
			},
		],
	});

/** Serve a movie and a room that plays it, answering each request with the
 * room as it then is. */
function serveRoom(
	initial: WatchRoom = room(),
	sources: Schemas["MediaSource"][] = [source("file-1", 360)],
) {
	let current = initial;
	const movie = factory.movie({ id: "movie-1", file_id: "file-1" });
	const change = (changes: Partial<WatchRoom>) => {
		current = { ...current, ...changes, revision: current.revision + 1 };
		return HttpResponse.json<WatchRoom>(current);
	};
	const base = `${BASE_URL}/v1/watch-rooms/:id`;
	server.use(
		http.get(`${BASE_URL}/v1/media/:id`, () =>
			HttpResponse.json({ media_type: "movie", ...movie }),
		),
		http.get(`${BASE_URL}/v1/media/:id/sources`, () =>
			HttpResponse.json<Schemas["MediaSourceConnection"]>(
				factory.connection(sources),
			),
		),
		http.post(`${base}/participants`, () =>
			HttpResponse.json<Schemas["JoinedWatchRoom"]>({
				participant_id: ME,
				room: current,
			}),
		),
		http.put(`${base}/participants/:participant`, () =>
			HttpResponse.json<WatchRoom>(current),
		),
		http.delete(
			`${base}/participants/:participant`,
			() => new HttpResponse(null, { status: 204 }),
		),
		http.put(`${base}/playback`, async ({ request }) =>
			change((await request.json()) as Partial<WatchRoom>),
		),
		http.put(`${base}/settings`, async ({ request }) =>
			change({ settings: (await request.json()) as WatchRoom["settings"] }),
		),
	);
}

/** Gives the page its media element, ready to play. */
async function mountVideo() {
	await screen.findByTestId("video-player");
	const video = document.createElement("video");
	const state = { paused: true, readyState: 4, currentTime: 0 };
	Object.defineProperties(video, {
		paused: { get: () => state.paused },
		readyState: { get: () => state.readyState },
		duration: { value: 1_000 },
		currentTime: { get: () => state.currentTime },
	});
	const set = (paused: boolean) => {
		if (state.paused === paused) return;
		state.paused = paused;
		video.dispatchEvent(new Event(paused ? "pause" : "play"));
	};
	video.play = async () => set(false);
	video.pause = () => set(true);
	await act(async () => stage.props?.onVideo?.(video));
	return { video, state };
}

const sendRoom = (overrides: Partial<WatchRoom>) =>
	FakeEventSource.current().sendRaw(JSON.stringify(room(overrides)));

async function joinRoom() {
	renderRoute(`/watch/${ROOM}`);
	await userEvent.click(await screen.findByRole("button", { name: "Join" }));
	const mounted = await mountVideo();
	FakeEventSource.current().open();
	return mounted;
}

/** Raise one of the player's events. */
const raise = (event: (props: VideoPlayerProps) => void) =>
	act(async () => {
		if (!stage.props) throw new Error("no player is on the page");
		event(stage.props);
	});

/** Join a room that is playing, with the film `secs` in. */
async function watchFrom(secs: number, overrides: Partial<WatchRoom> = {}) {
	const mounted = await joinRoom();
	mounted.state.currentTime = secs;
	sendRoom({
		revision: 2,
		is_playing: true,
		position_secs: secs,
		...overrides,
	});
	await raise((p) => p.onStarted?.(null));
	await raise((p) => p.onPlayingChange?.(true));
	await raise((p) => p.onPosition?.(secs, 1_000, false));
	return mounted;
}

const playbackSent = (requests: ReturnType<typeof recordRequests>) =>
	requests
		.matching("PUT", `/v1/watch-rooms/${ROOM}/playback`)
		.map(({ body }) => body);

stubEventSource();

beforeEach(() => {
	forgetLinkSpeeds();
	vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue(
		"probably",
	);
});

afterEach(() => {
	localStorage.clear();
	sessionStorage.clear();
	vi.restoreAllMocks();
});

describe("/watch/$id", () => {
	it("says that the others will see the viewer's name, and joins only once asked", async () => {
		serveRoom();
		const requests = recordRequests();
		renderRoute(`/watch/${ROOM}`);
		const join = await screen.findByRole("button", { name: "Join" });
		expect(
			screen.getByText(/They will see your name, Test User/),
		).toBeInTheDocument();
		const joins = () =>
			requests.matching("POST", `/v1/watch-rooms/${ROOM}/participants`);
		expect(joins()).toEqual([]);

		await userEvent.click(join);
		const people = await screen.findByRole("list", { name: "People" });
		expect(people).toHaveTextContent("Ana (host)");
		expect(people).toHaveTextContent("Ben (you)");
		expect(joins()).toHaveLength(1);
		const stream = FakeEventSource.current();
		expect(stream.url).toBe(`${BASE_URL}${PLACE}/events`);
		expect(stream.withCredentials).toBe(true);
	});

	it("tells somebody it is not for no more than that", async () => {
		serveRoom();
		server.use(
			http.post(`${BASE_URL}/v1/watch-rooms/:id/participants`, () =>
				problem(404, "Watch room not found", "#watch-room-not-found"),
			),
		);
		const requests = recordRequests();
		renderRoute(`/watch/${ROOM}`);
		await userEvent.click(await screen.findByRole("button", { name: "Join" }));
		expect(
			await screen.findByRole("heading", {
				name: "There is nothing to join here",
			}),
		).toBeInTheDocument();
		expect(requests.all().some(({ path }) => path.includes("/media"))).toBe(
			false,
		);
	});

	it("plays and pauses the element as the room does", async () => {
		serveRoom();
		const requests = recordRequests();
		const { video } = await joinRoom();
		sendRoom({ revision: 2, is_playing: true });
		expect(video.paused).toBe(false);
		expect(screen.getByText("Playing for everyone.")).toBeInTheDocument();

		const [ana, ben] = room().participants;
		sendRoom({
			revision: 3,
			is_playing: true,
			is_waiting: true,
			participants: [{ ...ana, is_stalled: true }, ben],
		});
		expect(video.paused).toBe(true);
		expect(
			screen.getByText("Waiting for Ana, whose film is loading."),
		).toBeInTheDocument();
		// None of it was the viewer's doing.
		expect(
			requests.matching("PUT", `/v1/watch-rooms/${ROOM}/playback`),
		).toEqual([]);
	});

	it("starts where the room is", async () => {
		serveRoom(room({ position_secs: 321 }));
		await joinRoom();
		expect(stage.props?.startTime).toBe(321);
		expect(stage.props?.autoPlay).toBe(false);
	});

	it("sends the viewer's own pause and seek to the others", async () => {
		serveRoom();
		const requests = recordRequests();
		const { video, state } = await joinRoom();
		sendRoom({ revision: 2, is_playing: true });
		const sent = () =>
			requests
				.matching("PUT", `/v1/watch-rooms/${ROOM}/playback`)
				.map(({ body }) => body);

		state.currentTime = 0.2;
		act(() => video.pause());
		await waitFor(() =>
			expect(sent()).toEqual([{ is_playing: false, position_secs: 0.2 }]),
		);
		await screen.findByText("Paused for everyone.");
		state.currentTime = 500;
		act(() => {
			video.dispatchEvent(new Event("seeking"));
		});
		await waitFor(() =>
			expect(sent()[1]).toEqual({ is_playing: false, position_secs: 500 }),
		);
	});

	it("does not send the seek that takes this viewer to the others", async () => {
		serveRoom();
		const requests = recordRequests();
		const { video, state } = await joinRoom();
		sendRoom({ revision: 2, position_secs: 400 });
		await waitFor(() => expect(stage.props?.startTime).toBe(400));
		// As the player then does, a little off.
		state.currentTime = 400.1;
		await act(async () => {
			video.dispatchEvent(new Event("seeking"));
			video.dispatchEvent(new Event("seeked"));
		});
		expect(
			requests.matching("PUT", `/v1/watch-rooms/${ROOM}/playback`),
		).toEqual([]);
	});

	it("lets a guest of a host-only room pause alone", async () => {
		serveRoom(room({ settings: { controls: "host", on_stall: "wait" } }));
		const requests = recordRequests();
		const { video } = await joinRoom();
		const settings = { controls: "host", on_stall: "wait" } as const;
		sendRoom({ revision: 2, is_playing: true, settings });
		expect(screen.queryByRole("combobox", { name: /Who can/ })).toBeNull();

		act(() => video.pause());
		expect(
			await screen.findByText(/You paused, and the others are still watching/),
		).toBeInTheDocument();
		await act(async () => video.play());
		expect(screen.getByText("Playing for everyone.")).toBeInTheDocument();
		expect(
			requests.matching("PUT", `/v1/watch-rooms/${ROOM}/playback`),
		).toEqual([]);
	});

	it("lets the host choose who controls and what a stall does", async () => {
		serveRoom(room(hosted()));
		const requests = recordRequests();
		await joinRoom();
		await userEvent.selectOptions(
			screen.getByRole("combobox", { name: /Who can pause and seek/ }),
			"Only me",
		);
		const settings = `/v1/watch-rooms/${ROOM}/settings`;
		await waitFor(() =>
			expect(requests.matching("PUT", settings)[0]?.body).toEqual({
				controls: "host",
				on_stall: "wait",
			}),
		);
		await waitFor(() =>
			expect(
				screen.getByRole("combobox", { name: /Who can pause and seek/ }),
			).toHaveValue("host"),
		);
	});

	it("takes the same place again after a reload, without asking", async () => {
		serveRoom();
		const requests = recordRequests();
		sessionStorage.setItem(`beam:watch-room:${ROOM}`, ME);
		renderRoute(`/watch/${ROOM}`);
		await screen.findByRole("list", { name: "People" });
		const joins = requests.matching(
			"POST",
			`/v1/watch-rooms/${ROOM}/participants`,
		);
		expect(joins).toHaveLength(1);
		await waitFor(() => expect(joins[0].body).toEqual({ participant_id: ME }));
	});

	it("asks for its place again when the stream is refused, and goes on alone when the room is gone", async () => {
		serveRoom();
		const requests = recordRequests();
		const { video } = await joinRoom();
		const first = FakeEventSource.current();
		first.drop();
		expect(
			screen.getByText("The connection was lost. Trying again…"),
		).toBeInTheDocument();
		first.refuse();
		await waitFor(() => expect(FakeEventSource.instances).toHaveLength(2), {
			timeout: 3_000,
		});
		FakeEventSource.current().open();
		expect(screen.getByText("Paused for everyone.")).toBeInTheDocument();
		await waitFor(() =>
			expect(
				requests.matching("POST", `/v1/watch-rooms/${ROOM}/participants`)[1]
					?.body,
			).toEqual({ participant_id: ME }),
		);

		server.use(
			http.post(`${BASE_URL}/v1/watch-rooms/:id/participants`, () =>
				problem(404, "Watch room not found", "#watch-room-not-found"),
			),
		);
		sendRoom({ revision: 2, is_playing: true });
		const player = screen.getByTestId("video-player");
		FakeEventSource.current().refuse();
		expect(
			await screen.findByText(
				"This room has ended. You are watching on your own.",
			),
		).toBeInTheDocument();
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/media/movie-1")).toHaveLength(2),
		);
		expect(screen.getByTestId("video-player")).toBe(player);
		expect(video.paused).toBe(false);
		expect(screen.queryByRole("list", { name: "People" })).toBeNull();
		expect(
			screen.getByRole("link", { name: "Go to the title" }),
		).toHaveAttribute("href", "/media/movie-1");
		expect(sessionStorage).toHaveLength(0);

		// A pause is now this viewer's alone.
		await act(async () => video.pause());
		expect(playbackSent(requests)).toEqual([]);
		expect(FakeEventSource.instances).toHaveLength(2);
	});

	it("closes the film of a room its viewer may no longer be in", async () => {
		serveRoom();
		await joinRoom();
		server.use(
			http.post(`${BASE_URL}/v1/watch-rooms/:id/participants`, () =>
				problem(404, "Watch room not found", "#watch-room-not-found"),
			),
			http.get(`${BASE_URL}/v1/media/:id`, () =>
				problem(404, "Media not found", "#media-not-found"),
			),
		);
		FakeEventSource.current().refuse();
		expect(
			await screen.findByRole("heading", {
				name: "There is nothing to join here",
			}),
		).toBeInTheDocument();
		expect(screen.queryByTestId("video-player")).toBeNull();
	});

	it("puts the new file where the room is on a change of version, and tells the others nothing", async () => {
		serveRoom(room(), [source("file-1", 360), source("file-2", 240)]);
		const requests = recordRequests();
		const { video, state } = await watchFrom(100);
		await userEvent.selectOptions(
			await screen.findByRole("combobox", { name: "Version" }),
			"file-2",
		);
		expect(stage.props?.src).toContain("/file-2/");
		expect(stage.props?.startTime).toBe(100);

		// As an element does with a new file: it stops without saying so, and
		// starts at the beginning until it is sent elsewhere.
		Object.assign(state, { paused: true, readyState: 0, currentTime: 0 });
		const say = (...events: string[]) =>
			act(async () => {
				for (const event of events) video.dispatchEvent(new Event(event));
			});
		await say("emptied");
		state.readyState = 1;
		await say("loadedmetadata");
		expect(video.paused).toBe(false);
		state.currentTime = stage.props?.startTime ?? 0;
		await say("seeking");
		state.readyState = 4;
		await say("seeked", "canplay");
		expect(state.currentTime).toBeGreaterThanOrEqual(100);
		expect(video.paused).toBe(false);
		expect(playbackSent(requests)).toEqual([]);
	});

	describe("skipping", () => {
		const INTRO = { kind: "intro", start_ms: 10_000, end_ms: 40_000 } as const;

		it("asks first, whatever the viewer's settings, and then moves everyone", async () => {
			localStorage.setItem("beam:skip", '{"intro":"automatic"}');
			serveRoom(room(), [source("file-1", 360, [INTRO])]);
			const requests = recordRequests();
			await watchFrom(9);
			await raise((p) => p.onPosition?.(12, 1_000, false));
			const skip = await screen.findByRole("button", { name: "Skip intro" });
			expect(playbackSent(requests)).toEqual([]);

			await userEvent.click(skip);
			await waitFor(() =>
				expect(playbackSent(requests)).toEqual([
					{ is_playing: true, position_secs: expect.closeTo(40, 0) },
				]),
			);
			expect(stage.props?.startTime).toBeCloseTo(40, 0);
		});

		it("is not offered to a guest who may not control the room", async () => {
			serveRoom(room(), [source("file-1", 360, [INTRO])]);
			const { state } = await watchFrom(9);
			// In step with the room, which so does not move it and end the offer.
			state.currentTime = 12;
			await raise((p) => p.onPosition?.(12, 1_000, false));
			await screen.findByRole("button", { name: "Skip intro" });
			sendRoom({
				revision: 3,
				is_playing: true,
				position_secs: 12,
				settings: { controls: "host", on_stall: "wait" },
			});
			expect(screen.queryByRole("button", { name: "Skip intro" })).toBeNull();
		});
	});

	describe("a connection that drops", () => {
		const answers = (answer: () => Response | Promise<Response>) =>
			server.use(http.head(`${BASE_URL}/v1/files/:id/stream`, answer));
		const notice = () => screen.queryByText("Reconnecting…");
		const reconnect = async () => {
			answers(() => new HttpResponse(null, { status: 200 }));
			window.dispatchEvent(new Event("online"));
			await waitFor(() => expect(stage.props?.src).toContain("#1"));
		};

		it("is ridden out while the others go on, and the film comes back where they are", async () => {
			serveRoom();
			answers(() => HttpResponse.error());
			await watchFrom(77);
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");

			sendRoom({ revision: 3, is_playing: true, position_secs: 200 });
			await waitFor(() => expect(stage.props?.startTime).toBeCloseTo(200, -1));
			expect(notice()).toBeInTheDocument();

			await reconnect();
			expect(stage.props?.startTime).toBeCloseTo(200, -1);
			expect(notice()).toBeInTheDocument();
			await raise((p) => p.onStarted?.(null));
			expect(notice()).toBeNull();
		});

		it("is noticed where the room moves on while the failure is looked into, and given up in the end", async () => {
			serveRoom();
			let answer = () => {};
			const answered = new Promise<void>((resolve) => {
				answer = resolve;
			});
			answers(async () => {
				await answered;
				return HttpResponse.error();
			});
			await watchFrom(77);
			await raise((p) => p.onError?.(2));
			sendRoom({ revision: 3, is_playing: true, position_secs: 200 });
			await waitFor(() => expect(stage.props?.startTime).toBeCloseTo(200, -1));
			answer();
			await screen.findByText("Reconnecting…");

			const later = performance.now() + 60_000;
			vi.spyOn(performance, "now").mockReturnValue(later);
			window.dispatchEvent(new Event("online"));
			expect(await screen.findByRole("alert")).toBeInTheDocument();
			expect(notice()).toBeNull();
		});

		it("is ridden out again where the film fails once more while the room holds for it", async () => {
			serveRoom();
			answers(() => HttpResponse.error());
			const { video } = await watchFrom(77);
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			sendRoom({
				revision: 3,
				is_playing: true,
				is_waiting: true,
				position_secs: 77,
			});
			expect(video.paused).toBe(true);
			await raise((p) => p.onPlayingChange?.(false));
			await reconnect();
			expect(notice()).toBeInTheDocument();

			await raise((p) => p.onError?.(2));
			await waitFor(() => expect(stage.props?.src).toContain("#2"), {
				timeout: 4_000,
			});
			expect(notice()).toBeInTheDocument();
			expect(screen.queryByRole("alert")).toBeNull();
		});

		it("is ridden out again where the room begins to hold once the film is loaded again", async () => {
			serveRoom();
			answers(() => HttpResponse.error());
			const { video } = await watchFrom(77);
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			await reconnect();
			await raise((p) => p.onPlayingChange?.(true));
			await raise((p) => p.onWaitStarted?.(false));

			sendRoom({
				revision: 3,
				is_playing: true,
				is_waiting: true,
				position_secs: 77,
			});
			expect(video.paused).toBe(true);
			await raise((p) => p.onWaitEnded?.(false));
			await raise((p) => p.onPlayingChange?.(false));
			expect(notice()).toBeInTheDocument();

			await raise((p) => p.onError?.(2));
			await waitFor(() => expect(stage.props?.src).toContain("#2"), {
				timeout: 4_000,
			});
			expect(notice()).toBeInTheDocument();
			expect(screen.queryByRole("alert")).toBeNull();
		});

		it("is over where the viewer pauses once the film is loaded again, even before the room is told", async () => {
			serveRoom();
			answers(() => HttpResponse.error());
			await watchFrom(77);
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			await reconnect();
			await raise((p) => p.onWaitStarted?.(false));
			await raise((p) => p.onWaitEnded?.(false));
			expect(notice()).toBeNull();
		});

		it("is over once the film is loaded again for a guest who paused alone, though the room plays on", async () => {
			serveRoom();
			answers(() => HttpResponse.error());
			const { video } = await watchFrom(77, {
				settings: { controls: "host", on_stall: "wait" },
			});
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			await act(async () => video.pause());
			await raise((p) => p.onPlayingChange?.(false));
			await reconnect();
			await waitFor(() => expect(notice()).toBeNull());
		});

		it("is over once there is a picture, where the others have paused", async () => {
			serveRoom();
			answers(() => HttpResponse.error());
			const { video, state } = await watchFrom(77);
			await raise((p) => p.onError?.(2));
			await screen.findByText("Reconnecting…");
			await reconnect();
			Object.assign(state, { paused: true, readyState: 0 });
			sendRoom({ revision: 3, position_secs: 77 });
			expect(notice()).toBeInTheDocument();

			state.readyState = 4;
			await act(async () => {
				video.dispatchEvent(new Event("canplay"));
			});
			expect(video.paused).toBe(true);
			expect(notice()).toBeNull();
		});
	});

	it("leaves, and goes back to the title", async () => {
		serveRoom();
		const requests = recordRequests();
		await joinRoom();
		await userEvent.click(screen.getByRole("button", { name: "Leave" }));
		await waitFor(() =>
			expect(requests.matching("DELETE", PLACE)).toHaveLength(1),
		);
		expect(
			await screen.findByRole("button", { name: "Watch together" }),
		).toBeInTheDocument();
		expect(FakeEventSource.instances.at(-1)?.readyState).toBe(
			FakeEventSource.CLOSED,
		);
		expect(sessionStorage).toHaveLength(0);
	});
});

describe("/media/$id (watch together)", () => {
	it("starts a room where the viewer is, and goes to it", async () => {
		serveRoom(room(hosted()));
		server.use(
			http.post(`${BASE_URL}/v1/watch-rooms`, () =>
				HttpResponse.json<Schemas["JoinedWatchRoom"]>({
					participant_id: ME,
					room: room(hosted()),
				}),
			),
		);
		const requests = recordRequests();
		const { getLocation } = renderRoute("/media/movie-1");
		const start = await screen.findByRole("button", { name: "Watch together" });
		await act(async () => stage.props?.onPosition?.(90, 1_000, false));
		await userEvent.click(start);
		await waitFor(() => expect(getLocation()).toBe(`/watch/${ROOM}`));
		expect(requests.matching("POST", "/v1/watch-rooms")[0].body).toEqual({
			title_id: "movie-1",
			position_secs: 90,
		});
		// They have a place already, and are not asked to join.
		expect(await screen.findByRole("list", { name: "People" })).toBeVisible();
	});
});
