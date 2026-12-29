import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import type { VideoPlayerProps } from "@/components/VideoPlayer";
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

/** Serve a movie and a room that plays it, answering each request with the
 * room as it then is. */
function serveRoom(initial: WatchRoom = room()) {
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
				factory.connection([
					factory.mediaSource({
						file_id: "file-1",
						duration_secs: 1_000,
						video_tracks: [
							{ index: 0, codec: "h264", width: 640, height: 360 },
						],
					}),
				]),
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

stubEventSource();

beforeEach(() => {
	vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue(
		"probably",
	);
});

afterEach(() => {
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

	it("asks for its place again when the stream is refused, and stops when the room is gone", async () => {
		serveRoom();
		const requests = recordRequests();
		await joinRoom();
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
		FakeEventSource.current().refuse();
		expect(
			await screen.findByRole("heading", {
				name: "There is nothing to join here",
			}),
		).toBeInTheDocument();
		expect(sessionStorage).toHaveLength(0);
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
