import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import { BASE_URL, meUnauthenticatedHandler } from "@/test/handlers";
import { renderRoute, waitForRouter } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type SessionSummary = components["schemas"]["SessionSummary"];

const sessionA: SessionSummary = {
	id: "sess-a",
	name: "Firefox on Linux",
	current: true,
	device_hash: "a".repeat(64),
	ip: "203.0.113.7",
	created_at: "2023-11-14T22:13:20Z",
	last_active_at: "2023-11-14T23:13:20Z",
};

const sessionB: SessionSummary = {
	id: "sess-b",
	name: "Chrome on Android",
	current: false,
	device_hash: "b".repeat(64),
	ip: "198.51.100.4",
	created_at: "2023-11-03T08:26:40Z",
	last_active_at: "2023-11-03T09:26:40Z",
};

function serveSessions(status = 200) {
	server.use(
		http.get(`${BASE_URL}/v1/me`, () =>
			HttpResponse.json(
				factory.user({
					display_name: "Ada Lovelace",
					email: "ada@example.com",
				}),
			),
		),
		http.get(`${BASE_URL}/v1/sessions`, () =>
			status === 200
				? HttpResponse.json<components["schemas"]["SessionConnection"]>(
						factory.connection([sessionA, sessionB]),
					)
				: problem(status, "boom", "#internal"),
		),
	);
}

describe("/profile", () => {
	afterEach(() => {
		vi.unstubAllGlobals();
	});

	it("remembers what to do about each kind of span", async () => {
		serveSessions();
		const user = userEvent.setup();
		const { unmount } = renderRoute("/profile");
		const intros = await screen.findByRole("combobox", { name: "Intros" });
		expect(intros).toHaveDisplayValue("Show a button");
		await user.selectOptions(intros, "Skip automatically");
		unmount();

		renderRoute("/profile");
		expect(
			await screen.findByRole("combobox", { name: "Intros" }),
		).toHaveDisplayValue("Skip automatically");
		expect(
			screen.getByRole("combobox", { name: "Credits" }),
		).toHaveDisplayValue("Show a button");
	});

	it("redirects to login when the session is not authenticated", async () => {
		server.use(meUnauthenticatedHandler);

		const { getLocation } = renderRoute("/profile");
		await waitForRouter();

		await waitFor(() =>
			expect(getLocation()).toBe("/login?redirect=%2Fprofile"),
		);
	});

	it("names each session's device, and marks this one", async () => {
		serveSessions();
		renderRoute("/profile");

		expect(await screen.findByText("203.0.113.7")).toBeInTheDocument();
		expect(screen.getByText("198.51.100.4")).toBeInTheDocument();
		const rows = screen
			.getAllByRole("listitem")
			.filter((row) => within(row).queryByRole("button", { name: "Revoke" }));
		expect(within(rows[0]).getByText("Firefox on Linux")).toBeInTheDocument();
		expect(within(rows[0]).getByText("This device")).toBeInTheDocument();
		expect(within(rows[1]).getByText("Chrome on Android")).toBeInTheDocument();
		expect(within(rows[1]).queryByText("This device")).toBeNull();
		expect(screen.getAllByRole("button", { name: "Revoke" })).toHaveLength(2);
	});

	it("renames a session, and keeps what was typed when that is refused", async () => {
		const requests = recordRequests();
		serveSessions();
		server.use(
			http.patch(
				`${BASE_URL}/v1/sessions/:id`,
				() => problem(422, "Too odd a name", "#validation-failed"),
				{ once: true },
			),
			http.patch(`${BASE_URL}/v1/sessions/:id`, () =>
				HttpResponse.json<SessionSummary>(sessionB),
			),
		);
		const user = userEvent.setup();
		renderRoute("/profile");

		await user.click(
			await screen.findByRole("button", { name: "Rename Chrome on Android" }),
		);
		const field = screen.getByRole("textbox", { name: "Device name" });
		await user.clear(field);
		await user.type(field, " Kitchen tablet ");
		await user.click(screen.getByRole("button", { name: "Save" }));
		expect(await screen.findByText(/Too odd a name/)).toBeInTheDocument();
		expect(field).toHaveValue(" Kitchen tablet ");

		await user.click(screen.getByRole("button", { name: "Save" }));
		await waitFor(() => expect(field).not.toBeInTheDocument());
		const renames = requests.matching("PATCH", "/v1/sessions/sess-b");
		expect(renames.map(({ body }) => body)).toEqual([
			{ name: "Kitchen tablet" },
			{ name: "Kitchen tablet" },
		]);
		expect(requests.matching("GET", "/v1/sessions")).toHaveLength(2);
	});

	it("revokes a session by id and refetches the list", async () => {
		const requests = recordRequests();
		serveSessions();
		const user = userEvent.setup();
		renderRoute("/profile");

		const revokeButtons = await screen.findAllByRole("button", {
			name: "Revoke",
		});
		await user.click(revokeButtons[0]);

		await waitFor(() =>
			expect(requests.matching("DELETE", "/v1/sessions/sess-a")).toHaveLength(
				1,
			),
		);
		// invalidateQueries triggers a refetch: the sessions GET runs again.
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/sessions").length).toBeGreaterThan(
				1,
			),
		);
	});

	it("signs out of all sessions and routes through the login flow", async () => {
		const requests = recordRequests();
		serveSessions();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => true),
		);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/profile");

		await user.click(
			await screen.findByRole("button", { name: /sign out all sessions/i }),
		);

		await waitFor(() =>
			expect(requests.matching("POST", "/v1/logout-all")).toHaveLength(1),
		);
		await waitFor(() => expect(getLocation()).toBe("/login"));
	});

	it("does not fire logout-all when the confirmation is dismissed", async () => {
		const requests = recordRequests();
		serveSessions();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => false),
		);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/profile");

		await user.click(
			await screen.findByRole("button", { name: /sign out all sessions/i }),
		);

		await waitFor(() =>
			expect(screen.getByText("203.0.113.7")).toBeInTheDocument(),
		);
		expect(requests.matching("POST", "/v1/logout-all")).toEqual([]);
		expect(getLocation()).toBe("/profile");
	});

	describe("playback languages", () => {
		function serveLanguages(
			stored: components["schemas"]["LanguagePreferenceSettings"],
		) {
			server.use(
				http.get(`${BASE_URL}/v1/me/language-preferences`, () =>
					HttpResponse.json(stored),
				),
			);
		}

		it("shows the stored preferences and saves edits as the server stores them", async () => {
			const requests = recordRequests();
			serveSessions();
			serveLanguages({
				audio_languages: ["eng"],
				subtitle_languages: [],
				subtitle_mode: "forced_only",
			});
			// The server answers each language as the code tracks carry.
			server.use(
				http.put(`${BASE_URL}/v1/me/language-preferences`, () =>
					HttpResponse.json<
						components["schemas"]["LanguagePreferenceSettings"]
					>({
						audio_languages: ["jpn", "eng"],
						subtitle_languages: ["eng"],
						subtitle_mode: "on",
					}),
				),
			);
			const user = userEvent.setup();
			renderRoute("/profile");

			const audio = await screen.findByLabelText("Audio languages");
			expect(audio).toHaveValue("eng");
			expect(screen.getByLabelText("Subtitles")).toHaveValue("forced_only");

			await user.clear(audio);
			await user.type(audio, "ja, English");
			await user.type(screen.getByLabelText("Subtitle languages"), "en,");
			await user.selectOptions(screen.getByLabelText("Subtitles"), "on");
			await user.click(screen.getByRole("button", { name: "Save languages" }));

			await waitFor(() =>
				expect(
					requests.matching("PUT", "/v1/me/language-preferences")[0]?.body,
				).toEqual({
					audio_languages: ["ja", "English"],
					subtitle_languages: ["en"],
					subtitle_mode: "on",
				}),
			);
			await waitFor(() =>
				expect(screen.getByLabelText("Audio languages")).toHaveValue(
					"jpn, eng",
				),
			);
		});

		it("offers a retry when the preferences cannot be read", async () => {
			const requests = recordRequests();
			serveSessions();
			server.use(
				http.get(`${BASE_URL}/v1/me/language-preferences`, () =>
					problem(500, "boom", "#internal"),
				),
			);
			const user = userEvent.setup();
			renderRoute("/profile");

			expect(
				await screen.findByText(/Failed to load language preferences/),
			).toBeInTheDocument();
			serveLanguages({
				audio_languages: ["fre"],
				subtitle_languages: [],
				subtitle_mode: "off",
			});
			await user.click(screen.getByRole("button", { name: "Retry" }));

			expect(await screen.findByLabelText("Audio languages")).toHaveValue(
				"fre",
			);
			expect(
				requests.matching("GET", "/v1/me/language-preferences").length,
			).toBeGreaterThan(1);
		});

		it("says why the server refused a language", async () => {
			serveSessions();
			server.use(
				http.put(`${BASE_URL}/v1/me/language-preferences`, () =>
					problem(422, '"klingon" is not a language', "#validation-failed"),
				),
			);
			const user = userEvent.setup();
			renderRoute("/profile");

			const audio = await screen.findByLabelText("Audio languages");
			await user.type(audio, "klingon");
			await user.click(screen.getByRole("button", { name: "Save languages" }));

			expect(
				await screen.findByText(/"klingon" is not a language/),
			).toBeInTheDocument();
			expect(screen.getByLabelText("Audio languages")).toHaveValue("klingon");
		});
	});

	describe("Stacks", () => {
		const SERVER = "https://stacks.example.com";
		const linked = {
			account_name: "ada reads",
			linked_at: "2023-11-14T22:13:20Z",
		};

		/** Serve `link` until a test ends it. */
		function serveStacks(
			link: components["schemas"]["LinkedStacksAccount"] | null,
			replaces: typeof link = null,
		) {
			serveSessions();
			let current = { link, replaces };
			server.use(
				http.get(`${BASE_URL}/v1/me/stacks`, () =>
					HttpResponse.json<components["schemas"]["StacksAccountStatus"]>({
						server_url: SERVER,
						...current,
					}),
				),
				http.delete(`${BASE_URL}/v1/me/stacks/link`, () => {
					current = { link: null, replaces: null };
					return new HttpResponse(null, { status: 204 });
				}),
			);
		}

		it("is not mentioned without a Stacks server", async () => {
			serveSessions();
			const requests = recordRequests();
			renderRoute("/profile");
			await screen.findByText("Firefox on Linux");
			expect(requests.matching("GET", "/v1/me/stacks")).toHaveLength(1);
			expect(screen.queryByText(/Stacks/)).not.toBeInTheDocument();
		});

		it("sends the browser to Stacks to have a link approved", async () => {
			serveStacks(null);
			const approval = `${SERVER}/connect/beam#peer=p&code=c`;
			server.use(
				http.post(`${BASE_URL}/v1/me/stacks/pairing`, () =>
					HttpResponse.json({ approval_url: approval }),
				),
			);
			const assign = vi.fn();
			vi.stubGlobal("location", { ...window.location, assign });
			renderRoute("/profile");
			await userEvent.click(
				await screen.findByRole("button", { name: "Connect Stacks" }),
			);
			await waitFor(() => expect(assign).toHaveBeenCalledWith(approval));
		});

		it("says why no link could begin", async () => {
			serveStacks(null);
			server.use(
				http.post(`${BASE_URL}/v1/me/stacks/pairing`, () =>
					problem(404, "no Stacks server", "#link-not-configured"),
				),
			);
			renderRoute("/profile");
			await userEvent.click(
				await screen.findByRole("button", { name: "Connect Stacks" }),
			);
			expect(
				await screen.findByText(/Failed to connect Stacks: no Stacks server/),
			).toBeInTheDocument();
			expect(
				screen.getByRole("button", { name: "Connect Stacks" }),
			).toBeEnabled();
		});

		it("disconnects the linked account once the user agrees", async () => {
			serveStacks(linked);
			const agree = vi.fn().mockReturnValueOnce(false).mockReturnValue(true);
			vi.stubGlobal("confirm", agree);
			const requests = recordRequests();
			renderRoute("/profile");
			expect(await screen.findByText("ada reads")).toBeInTheDocument();
			expect(screen.getByText(/^Connected since/)).toBeInTheDocument();

			const disconnect = screen.getByRole("button", { name: "Disconnect" });
			await userEvent.click(disconnect);
			expect(requests.matching("DELETE", "/v1/me/stacks/link")).toEqual([]);
			await userEvent.click(disconnect);
			expect(
				await screen.findByRole("button", { name: "Connect Stacks" }),
			).toBeInTheDocument();
		});

		it("shows a link Stacks has yet to confirm, which can be given up", async () => {
			serveStacks({ ...linked, linked_at: null });
			renderRoute("/profile");
			expect(
				await screen.findByText(/Waiting for Stacks to confirm/),
			).toBeInTheDocument();
			await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
			expect(
				await screen.findByRole("button", { name: "Connect Stacks" }),
			).toBeInTheDocument();
		});

		it("asks before it gives up a pending link and the one it replaces", async () => {
			serveStacks({ account_name: "ada writes", linked_at: null }, linked);
			const agree = vi.fn().mockReturnValue(false);
			vi.stubGlobal("confirm", agree);
			const requests = recordRequests();
			renderRoute("/profile");
			expect(await screen.findByText("ada writes")).toBeInTheDocument();
			expect(
				screen.getByText("Until then, ada reads stays connected"),
			).toBeInTheDocument();
			await userEvent.click(screen.getByRole("button", { name: "Disconnect" }));
			expect(agree).toHaveBeenCalledOnce();
			expect(requests.matching("DELETE", "/v1/me/stacks/link")).toEqual([]);
		});

		it("can be asked for again when it does not load", async () => {
			serveStacks(linked);
			server.use(
				http.get(
					`${BASE_URL}/v1/me/stacks`,
					() => problem(500, "boom", "#internal"),
					{ once: true },
				),
			);
			renderRoute("/profile");
			expect(
				await screen.findByText(/Failed to load your Stacks account/),
			).toBeInTheDocument();
			await userEvent.click(screen.getByRole("button", { name: "Retry" }));
			expect(await screen.findByText("ada reads")).toBeInTheDocument();
		});
	});

	it("shows an error state when the sessions request fails", async () => {
		serveSessions(500);
		renderRoute("/profile");

		expect(
			await screen.findByText(/Failed to load active sessions/),
		).toBeInTheDocument();
	});

	// The sessions list renders its query error inline rather than through the
	// route error boundary, so the taxonomy has to reach the screen by a
	// different path than the one RouteError.test.tsx covers. A 4xx problem
	// document's own sentence is shown; the fallback is not.
	it("shows the server's explanation when the sessions request is refused", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/me`, () =>
				HttpResponse.json(factory.user({ display_name: "Ada Lovelace" })),
			),
			http.get(`${BASE_URL}/v1/sessions`, () =>
				problem(403, "This account has been removed", "#account-removed"),
			),
		);
		renderRoute("/profile");

		expect(
			await screen.findByText(/This account has been removed/),
		).toBeInTheDocument();
		expect(
			screen.queryByText(/Failed to load active sessions/),
		).not.toBeInTheDocument();
	});
});
