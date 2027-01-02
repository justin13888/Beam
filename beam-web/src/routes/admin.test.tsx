import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import { FakeEventSource, stubEventSource } from "@/test/eventSource";
import * as factory from "@/test/factories";
import { BASE_URL, meUnauthenticatedHandler } from "@/test/handlers";
import { renderRoute, waitForRouter } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";
import openapi from "../../openapi.json";

stubEventSource();

type AdminLogEntry = components["schemas"]["AdminLogEntry"];
type AdminStatus = components["schemas"]["AdminStatus"];

/** The operator running these tests. Their own row must not offer a disable. */
const operator = factory.user({
	id: "user-1",
	display_name: "Ada Lovelace",
	email: "ada@example.com",
	is_admin: true,
});

const statusResponse: AdminStatus = factory.adminStatus({
	// 3d 4h 12m exactly: 3*86400 + 4*3600 + 12*60 = 274320
	uptime_secs: 274320,
	version: "1.2.3",
	counts: { users: 7, libraries: 3, files: 4242 },
	enrichment: { pending: 5, enriched: 900, unmatched: 11, failed: 2 },
	recent_scans: [
		{
			level: "info",
			message: "Scanned Movies library",
			created_at: "2024-06-01T12:00:00Z",
		},
		{
			level: "error",
			message: "Failed to read /media/broken.mkv",
			created_at: "2024-06-01T11:00:00Z",
		},
	],
});

const serverStartedLog: AdminLogEntry = {
	id: "log-1",
	level: "info",
	category: "system",
	message: "Server started",
	created_at: "2024-06-01T00:00:00Z",
	details: null,
};

/**
 * A page of a counted connection. The first page (no `after`) reports a next
 * page after `cursor-1` whenever `total` is more than it holds; any later page
 * is the last, so a two-page list ends after one Next.
 */
function counted<T>(request: Request, items: T[], total: number) {
	const isFirst = !new URL(request.url).searchParams.has("after");
	const more = isFirst && total > items.length;
	return factory.countedConnection(
		items,
		{
			has_previous_page: !isFirst,
			has_next_page: more,
			end_cursor: more ? "cursor-1" : null,
		},
		total,
	);
}

function serveAdmin({
	users = [factory.adminUser({ id: "user-2", display_name: "Grace Hopper" })],
	total = 1,
	status = statusResponse,
	logs = [] as AdminLogEntry[],
	logCount = 0,
	admin = true,
} = {}) {
	server.use(
		http.get(`${BASE_URL}/v1/me`, () =>
			HttpResponse.json(factory.user({ ...operator, is_admin: admin })),
		),
		http.get(`${BASE_URL}/v1/admin/users`, ({ request }) =>
			HttpResponse.json<components["schemas"]["AdminUserConnection"]>(
				counted(request, users, total),
			),
		),
		http.get(`${BASE_URL}/v1/admin/status`, () =>
			HttpResponse.json<AdminStatus>(status),
		),
		http.get(`${BASE_URL}/v1/admin/logs`, ({ request }) =>
			HttpResponse.json<components["schemas"]["AdminLogConnection"]>(
				counted(request, logs, logCount),
			),
		),
	);
}

describe("/admin access", () => {
	afterEach(() => {
		vi.unstubAllGlobals();
	});

	it("redirects an unauthenticated visitor to login", async () => {
		server.use(meUnauthenticatedHandler);

		const { getLocation } = renderRoute("/admin");
		await waitForRouter();

		// `tab` defaults into the URL via `validateSearch`, so the captured
		// redirect carries it -- which is the point: signing in lands the
		// operator back on the tab they asked for.
		await waitFor(() =>
			expect(getLocation()).toBe("/login?redirect=%2Fadmin%3Ftab%3Dlogs"),
		);
	});

	it("keeps a signed-in non-admin out of the admin surface", async () => {
		serveAdmin({ admin: false });

		const { getLocation } = renderRoute("/admin");
		await waitForRouter();

		await waitFor(() => expect(getLocation()).not.toContain("/admin"));
	});
});

describe("/admin tabs", () => {
	afterEach(() => {
		vi.unstubAllGlobals();
	});

	it("renders the three tabs and switches via URL search state", async () => {
		serveAdmin();
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/admin?tab=logs");

		expect(
			await screen.findByRole("button", { name: "Users" }),
		).toBeInTheDocument();
		expect(screen.getByRole("button", { name: "Status" })).toBeInTheDocument();
		expect(screen.getByRole("button", { name: "Logs" })).toBeInTheDocument();

		await user.click(screen.getByRole("button", { name: "Users" }));

		await waitFor(() => expect(getLocation()).toBe("/admin?tab=users"));
	});
});

describe("/admin users tab", () => {
	afterEach(() => {
		vi.unstubAllGlobals();
	});

	it("renders a row per user with name, email, admin badge, and disabled state", async () => {
		serveAdmin({
			users: [
				factory.adminUser({
					id: "user-2",
					display_name: "Grace Hopper",
					email: "grace@example.com",
				}),
				factory.adminUser({
					id: "user-3",
					display_name: "Alan Turing",
					email: "alan@example.com",
					is_admin: true,
				}),
				factory.adminUser({
					id: "user-4",
					display_name: "Katherine Johnson",
					email: "katherine@example.com",
					disabled: true,
				}),
			],
			total: 3,
		});
		renderRoute("/admin?tab=users");

		expect(await screen.findByText("Grace Hopper")).toBeInTheDocument();
		expect(screen.getByText("grace@example.com")).toBeInTheDocument();
		expect(screen.getByText("Alan Turing")).toBeInTheDocument();
		// The header also greets an admin operator with an "Admin" link, so
		// scope the badge assertions to the user's own row.
		const row = (name: string) =>
			screen.getByText(name).closest("li") as HTMLElement;
		expect(row("Alan Turing")).toHaveTextContent("Admin");
		expect(row("Grace Hopper")).not.toHaveTextContent("Admin");
		expect(row("Katherine Johnson")).toHaveTextContent("Disabled");
		expect(row("Grace Hopper")).not.toHaveTextContent("Disabled");
	});

	it("disables a user by id, confirming first, then refetches the list", async () => {
		const requests = recordRequests();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => true),
		);
		serveAdmin();
		const user = userEvent.setup();
		renderRoute("/admin?tab=users");

		await user.click(await screen.findByRole("button", { name: /Disable/ }));

		await waitFor(() => {
			const patches = requests.matching("PATCH", "/v1/admin/users/user-2");
			expect(patches).toHaveLength(1);
			expect(patches[0].body).toEqual({ disabled: true });
		});
		// invalidateQueries(["admin","users"]) triggers a refetch.
		await waitFor(() =>
			expect(
				requests.matching("GET", "/v1/admin/users").length,
			).toBeGreaterThan(1),
		);
	});

	it("enables a disabled user without asking to confirm", async () => {
		const requests = recordRequests();
		const confirm = vi.fn(() => false);
		vi.stubGlobal("confirm", confirm);
		serveAdmin({
			users: [
				factory.adminUser({
					id: "user-2",
					display_name: "Grace Hopper",
					disabled: true,
				}),
			],
		});
		const user = userEvent.setup();
		renderRoute("/admin?tab=users");

		await user.click(await screen.findByRole("button", { name: "Enable" }));

		expect(
			await screen.findByText('Enabled "Grace Hopper"'),
		).toBeInTheDocument();
		expect(
			requests.matching("PATCH", "/v1/admin/users/user-2").map((r) => r.body),
		).toEqual([{ disabled: false }]);
		expect(confirm).not.toHaveBeenCalled();
	});

	it("says so when the users cannot be loaded", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/users`, () =>
				problem(
					400,
					"That cursor is not one of this list's",
					"#invalid-cursor",
				),
			),
		);
		renderRoute("/admin?tab=users");

		expect(await screen.findByText("Failed to load users")).toBeInTheDocument();
		expect(
			screen.getByText("That cursor is not one of this list's"),
		).toBeInTheDocument();
	});

	it("does not disable anything when the confirmation is declined", async () => {
		const requests = recordRequests();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => false),
		);
		serveAdmin();
		const user = userEvent.setup();
		renderRoute("/admin?tab=users");

		await user.click(await screen.findByRole("button", { name: /Disable/ }));

		await waitFor(() =>
			expect(screen.getByText("Grace Hopper")).toBeInTheDocument(),
		);
		expect(requests.matching("PATCH", "/v1/admin/users/user-2")).toEqual([]);
	});

	it("does not offer a disable action on the operator's own row", async () => {
		serveAdmin({
			users: [
				factory.adminUser({
					id: "user-1",
					display_name: "Ada Lovelace",
					email: "ada@example.com",
				}),
				factory.adminUser({
					id: "user-2",
					display_name: "Grace Hopper",
					email: "grace@example.com",
				}),
			],
			total: 2,
		});
		renderRoute("/admin?tab=users");

		await screen.findByText("Grace Hopper");
		expect(screen.getAllByRole("button", { name: /Disable/ })).toHaveLength(1);
		expect(screen.getByText("You")).toBeInTheDocument();
	});

	it("requests the next page after the first page's end cursor", async () => {
		const requests = recordRequests();
		serveAdmin({ total: 60 });
		const user = userEvent.setup();
		renderRoute("/admin?tab=users");

		await screen.findByText("Grace Hopper");
		const [first] = requests.matching("GET", "/v1/admin/users");
		expect(first.query.get("first")).toBe("50");
		expect(first.query.has("after")).toBe(false);

		await user.click(screen.getByRole("button", { name: "Next" }));

		await waitFor(() => {
			const gets = requests.matching("GET", "/v1/admin/users");
			const last = gets[gets.length - 1];
			expect(last.query.get("first")).toBe("50");
			expect(last.query.get("after")).toBe("cursor-1");
		});
	});
});

describe("/admin status tab", () => {
	it("renders humanized uptime, counts, enrichment tallies, and recent scans", async () => {
		serveAdmin();
		renderRoute("/admin?tab=status");

		expect(await screen.findByText("3d 4h 12m")).toBeInTheDocument();
		expect(screen.getByText("v1.2.3")).toBeInTheDocument();
		expect(screen.getByText("4242")).toBeInTheDocument();
		expect(screen.getByText("900")).toBeInTheDocument();
		expect(screen.getByText("11")).toBeInTheDocument();
		expect(screen.getByText("Scanned Movies library")).toBeInTheDocument();
		expect(
			screen.getByText("Failed to read /media/broken.mkv"),
		).toBeInTheDocument();
	});
});

describe("/admin status tab when it cannot be read", () => {
	const failStatus = () =>
		server.use(
			http.get(`${BASE_URL}/v1/admin/status`, () =>
				problem(500, "boom", "#internal"),
			),
		);

	it("offers a retry when there is nothing to show", async () => {
		serveAdmin();
		failStatus();
		const user = userEvent.setup();
		renderRoute("/admin?tab=status");

		expect(
			await screen.findByText("Failed to load system status"),
		).toBeInTheDocument();

		serveAdmin();
		await user.click(screen.getByRole("button", { name: "Retry" }));
		expect(await screen.findByText("3d 4h 12m")).toBeInTheDocument();
	});

	it("keeps the last good status through a failed refresh, and says it is old", async () => {
		serveAdmin();
		const user = userEvent.setup();
		renderRoute("/admin?tab=status");
		await screen.findByText("3d 4h 12m");
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();

		failStatus();
		await user.click(screen.getByRole("button", { name: "Refresh" }));

		expect(await screen.findByRole("alert")).toHaveTextContent(
			/Out of date: last updated .* Failed to load system status/,
		);
		expect(screen.getByText("3d 4h 12m")).toBeInTheDocument();
		expect(screen.getByText("4242")).toBeInTheDocument();

		serveAdmin();
		await user.click(screen.getByRole("button", { name: "Refresh" }));
		await waitFor(() =>
			expect(screen.queryByRole("alert")).not.toBeInTheDocument(),
		);
	});
});

const playbackReport = {
	enabled: false,
	from: "2026-09-24",
	to: "2026-10-23",
	retention_days: 400,
	totals: {
		started_count: 9,
		failed_count: 3,
		rebuffer_count: 4,
		rebuffer_total_ms: 9_000,
		source_switch_count: 2,
	},
	starts: [
		{
			client_kind: "android_tv",
			container: "matroska",
			video_codec: "hevc",
			audio_codec: "aac",
			height_class: "uhd",
			count: 9,
		},
	],
	start_failures: [
		{
			client_kind: "android_tv",
			reason: "audio_codec",
			stage: "preflight",
			container: "matroska",
			video_codec: "hevc",
			audio_codec: "truehd",
			height_class: "uhd",
			count: 3,
		},
	],
	rebuffers: [
		{
			client_kind: "android_tv",
			container: "matroska",
			video_codec: "hevc",
			height_class: "uhd",
			bitrate_class: "at_least_50_mbps",
			event_count: 4,
			total_ms: 9_000,
			histogram: [
				{ bucket: "under_1_secs", count: 1 },
				{ bucket: "from_1_to_3_secs", count: 3 },
				{ bucket: "from_3_to_10_secs", count: 0 },
				{ bucket: "from_10_to_30_secs", count: 0 },
				{ bucket: "at_least_30_secs", count: 0 },
			],
		},
	],
	source_switches: [
		{
			client_kind: "android_tv",
			trigger: "auto",
			from_height_class: "uhd",
			to_height_class: "fhd",
			count: 2,
		},
	],
};

describe("/admin playback tab", () => {
	it("shows failure rates, the stall histogram, and switches for the last thirty days", async () => {
		const requests = recordRequests();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/playback`, () =>
				HttpResponse.json(playbackReport),
			),
		);
		renderRoute("/admin?tab=playback");

		const byVideo = await screen.findByRole("region", {
			name: "Failure rate by video codec",
		});
		expect(byVideo).toHaveTextContent("hevc");
		expect(byVideo).toHaveTextContent("3 of 12 failed to start");
		expect(byVideo).toHaveTextContent("25%");
		expect(
			screen.getByRole("region", { name: "Failure rate by audio codec" }),
		).toHaveTextContent("truehd");
		expect(
			screen.getByRole("region", { name: "Failure rate by client" }),
		).toHaveTextContent("Android TV");
		expect(
			screen.getByRole("region", { name: "Stalls by length" }),
		).toHaveTextContent("1 to 3 s");
		expect(
			screen.getByRole("region", { name: "Source switches" }),
		).toHaveTextContent("4K to 1080p");
		expect(screen.getByText(/Collection is off/)).toBeInTheDocument();

		const sent = requests.matching("GET", "/v1/admin/telemetry/playback")[0];
		const from = new Date(`${sent.query.get("from")}T00:00:00Z`);
		const to = new Date(`${sent.query.get("to")}T00:00:00Z`);
		expect((to.getTime() - from.getTime()) / 86_400_000).toBe(29);
	});

	it("asks for the days picked", async () => {
		const requests = recordRequests();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/playback`, () =>
				HttpResponse.json(playbackReport),
			),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=playback");
		await screen.findByRole("region", { name: "Failure rate by client" });

		await user.click(screen.getByRole("button", { name: "7 days" }));

		await waitFor(() => {
			const gets = requests.matching("GET", "/v1/admin/telemetry/playback");
			const last = gets[gets.length - 1];
			const from = new Date(`${last.query.get("from")}T00:00:00Z`);
			const to = new Date(`${last.query.get("to")}T00:00:00Z`);
			expect((to.getTime() - from.getTime()) / 86_400_000).toBe(6);
		});
		expect(screen.getByRole("button", { name: "7 days" })).toHaveAttribute(
			"aria-pressed",
			"true",
		);
	});

	it("says what went wrong when the report cannot be read", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/playback`, () =>
				problem(400, "to is before from", "#invalid-date-range"),
			),
		);
		renderRoute("/admin?tab=playback");

		expect(
			await screen.findByText("Failed to load playback telemetry"),
		).toBeInTheDocument();
		expect(screen.getByText("to is before from")).toBeInTheDocument();
	});
});

describe("/admin logs tab", () => {
	it("renders the system log list", async () => {
		serveAdmin({ logs: [serverStartedLog], logCount: 1 });
		renderRoute("/admin?tab=logs");

		expect(await screen.findByText("System Logs")).toBeInTheDocument();
		expect(await screen.findByText("Server started")).toBeInTheDocument();
	});

	it("pages the log list after the end cursor, disabling Next on the last page", async () => {
		const requests = recordRequests();
		// 60 entries at PAGE_SIZE 50 => two pages, so the pager renders.
		serveAdmin({ logs: [serverStartedLog], logCount: 60 });
		const user = userEvent.setup();
		renderRoute("/admin?tab=logs");

		await screen.findByText("Server started");
		expect(screen.getByRole("button", { name: "Previous" })).toBeDisabled();

		await user.click(screen.getByRole("button", { name: "Next" }));

		await waitFor(() => {
			const gets = requests.matching("GET", "/v1/admin/logs");
			const last = gets[gets.length - 1];
			expect(last.query.get("first")).toBe("50");
			expect(last.query.get("after")).toBe("cursor-1");
		});
		// Page 2 of 2 is the last page: the server reports no page after it.
		await waitFor(() =>
			expect(screen.getByRole("button", { name: "Next" })).toBeDisabled(),
		);
		expect(screen.getByText("Page 2 of 2 (60 total)")).toBeInTheDocument();

		await user.click(screen.getByRole("button", { name: "Previous" }));

		expect(
			await screen.findByText("Page 1 of 2 (60 total)"),
		).toBeInTheDocument();
	});

	it("asks the server for the chosen level and category, from the first page", async () => {
		const requests = recordRequests();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/logs`, ({ request }) => {
				const query = new URL(request.url).searchParams;
				if (query.has("category")) {
					return HttpResponse.json(counted(request, [], 0));
				}
				return HttpResponse.json(
					query.has("level")
						? counted(
								request,
								[
									{
										...serverStartedLog,
										id: "log-2",
										level: "error" as const,
										message: "Disk full",
									},
								],
								1,
							)
						: counted(request, [serverStartedLog], 60),
				);
			}),
		);
		const sent = () => {
			const gets = requests.matching("GET", "/v1/admin/logs");
			return Object.fromEntries(gets[gets.length - 1].query);
		};
		const user = userEvent.setup();
		renderRoute("/admin?tab=logs");
		await screen.findByText("Server started");
		expect(sent()).toEqual({ first: "50" });
		await user.click(screen.getByRole("button", { name: "Next" }));
		await screen.findByText("Page 2 of 2 (60 total)");

		await user.selectOptions(screen.getByLabelText("Level"), "Error");

		expect(await screen.findByText("Disk full")).toBeInTheDocument();
		expect(screen.queryByText("Server started")).not.toBeInTheDocument();
		expect(sent()).toEqual({ level: "error", first: "50" });
		expect(screen.getByText("Page 1 of 1 (1 total)")).toBeInTheDocument();
		expect(screen.getByText("Matching Log Entries")).toBeInTheDocument();

		await user.selectOptions(screen.getByLabelText("Category"), "Metadata");

		expect(
			await screen.findByText("No log entries match these filters."),
		).toBeInTheDocument();
		expect(sent()).toEqual({
			level: "error",
			category: "enrichment",
			first: "50",
		});

		await user.selectOptions(screen.getByLabelText("Level"), "All levels");
		await user.selectOptions(
			screen.getByLabelText("Category"),
			"All categories",
		);

		expect(await screen.findByText("Server started")).toBeInTheDocument();
		expect(screen.getByText("Total Log Entries")).toBeInTheDocument();
	});

	it("starts again from the first page when the category changes", async () => {
		const requests = recordRequests();
		serveAdmin({ logs: [serverStartedLog], logCount: 60 });
		const user = userEvent.setup();
		renderRoute("/admin?tab=logs");
		await screen.findByText("Server started");
		await user.click(screen.getByRole("button", { name: "Next" }));
		await screen.findByText("Page 2 of 2 (60 total)");

		await user.selectOptions(screen.getByLabelText("Category"), "System");

		await screen.findByText("Page 1 of 2 (60 total)");
		const gets = requests.matching("GET", "/v1/admin/logs");
		expect(Object.fromEntries(gets[gets.length - 1].query)).toEqual({
			category: "system",
			first: "50",
		});
	});
});

describe("/admin live activity", () => {
	const feed = () => screen.findByRole("region", { name: "Live activity" });

	it("opens with recent history and adds live events of every category", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/events`, () =>
				HttpResponse.json(
					factory.connection([
						factory.adminEvent({
							id: "past",
							category: "library_scan",
							message: "Scanned before this page opened",
						}),
					]),
				),
			),
		);
		renderRoute("/admin?tab=logs");
		const region = await feed();
		expect(
			await within(region).findByText("Scanned before this page opened"),
		).toBeInTheDocument();
		expect(region).toHaveTextContent("Connecting…");

		const stream = FakeEventSource.current();
		stream.open();
		expect(region).toHaveTextContent("Connected");
		stream.send(
			factory.scanEvent(factory.scanJob(), "progress", {
				total_count: 8,
				processed_count: 2,
			}),
		);
		stream.send(
			factory.adminEvent({
				id: "title",
				category: "enrichment",
				message: "No match for Arival",
				enrichment: {
					media_id: "media-1",
					kind: "movie",
					title: "Arival",
					status: "unmatched",
				},
			}),
		);
		stream.send(factory.adminEvent({ id: "system", category: "system" }));

		for (const label of [
			"Library Scan",
			"Scan Progress",
			"Metadata",
			"System",
		]) {
			expect(within(region).getByText(label)).toBeInTheDocument();
		}
		expect(region).toHaveTextContent("Scanning 2 of 8 files");
		expect(
			within(region).getByRole("link", { name: "Fix match" }),
		).toHaveAttribute("href", "/admin?tab=metadata&media=media-1");
	});

	it("says so when the log cannot be loaded, and still shows live events", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/logs`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		renderRoute("/admin?tab=logs");

		expect(await screen.findByText("Failed to load logs")).toBeInTheDocument();
		FakeEventSource.current().send(factory.adminEvent());
		expect(screen.getByText("Server started")).toBeInTheDocument();
	});
});

const MEDIA_ID = "22222222-2222-2222-2222-222222222222";
const TITLE_PATH = `/v1/admin/media/${MEDIA_ID}`;

describe("/admin metadata tab", () => {
	it("lists unmatched titles first, and those of any other status", async () => {
		const requests = recordRequests();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/enrichment`, ({ request }) => {
				const status = new URL(request.url).searchParams.get("status");
				return HttpResponse.json(
					factory.countedConnection([
						status === "failed"
							? factory.mediaEnrichment({
									title: "Heat",
									status: "failed",
									last_error: "The provider timed out",
								})
							: factory.mediaEnrichment(),
					]),
				);
			}),
		);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/admin?tab=metadata");

		expect(await screen.findByText("Arival (2016)")).toBeInTheDocument();
		await user.click(screen.getByRole("button", { name: "Failed" }));
		expect(
			await screen.findByText("The provider timed out"),
		).toBeInTheDocument();
		expect(getLocation()).toBe("/admin?tab=metadata&status=failed");
		await user.click(screen.getByRole("button", { name: "All" }));
		await screen.findByText("Arival (2016)");

		expect(
			requests
				.matching("GET", "/v1/admin/enrichment")
				.map(({ query }) => query.get("status")),
		).toEqual(["unmatched", "failed", null]);
	});

	it("pages the list after the end cursor", async () => {
		const requests = recordRequests();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/enrichment`, ({ request }) =>
				HttpResponse.json(counted(request, [factory.mediaEnrichment()], 60)),
			),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=metadata");

		await screen.findByText("Arival (2016)");
		await user.click(screen.getByRole("button", { name: "Next" }));
		await waitFor(() =>
			expect(
				requests
					.matching("GET", "/v1/admin/enrichment")
					.map(({ query }) => [query.get("status"), query.get("after")]),
			).toEqual([
				["unmatched", null],
				["unmatched", "cursor-1"],
			]),
		);
	});

	it("steps back to the page before when a later page's last title leaves the filter", async () => {
		serveAdmin();
		let unmatched = [
			factory.mediaEnrichment(),
			factory.mediaEnrichment({ media_id: "media-2", title: "Dark" }),
		];
		server.use(
			http.get(`${BASE_URL}/v1/admin/enrichment`, ({ request }) => {
				const later = new URL(request.url).searchParams.has("after");
				const items = later ? unmatched.slice(1) : unmatched.slice(0, 1);
				return HttpResponse.json(counted(request, items, unmatched.length));
			}),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=metadata");

		await screen.findByText("Arival (2016)");
		await user.click(screen.getByRole("button", { name: "Next" }));
		await screen.findByText("Dark (2016)");
		unmatched = unmatched.slice(0, 1);
		// Opening the stream reads the list again.
		FakeEventSource.current().open();

		expect(await screen.findByText("Arival (2016)")).toBeInTheDocument();
		expect(
			screen.queryByText("No titles have this status."),
		).not.toBeInTheDocument();
		expect(await screen.findByText("1 total")).toBeInTheDocument();
	});

	it("claims nothing about files a server from before them does not send", async () => {
		serveAdmin();
		serveTitle({ files: undefined, file_count: undefined });
		const user = userEvent.setup();
		renderRoute("/admin?tab=metadata");

		const row = await screen.findByRole("button", { name: /Arival/ });
		expect(row).not.toHaveTextContent(/files/i);
		await user.click(row);
		const title = await screen.findByRole("region", { name: "Title" });
		expect(title).not.toHaveTextContent(/files/i);
	});

	it("says why the list could not be loaded", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/enrichment`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		renderRoute("/admin?tab=metadata");
		expect(
			await screen.findByText("Failed to load titles"),
		).toBeInTheDocument();
	});

	/** A title the server holds, changed by the requests that change it. */
	function serveTitle(initial: Partial<factory.MediaEnrichment> = {}) {
		const held = { title: factory.mediaEnrichment(initial) };
		server.use(
			http.get(`${BASE_URL}/v1/admin/media/:id/enrichment`, () =>
				HttpResponse.json(held.title),
			),
			http.get(`${BASE_URL}/v1/admin/enrichment`, () =>
				HttpResponse.json(factory.countedConnection([held.title])),
			),
			http.get(`${BASE_URL}/v1/admin/media/:id/match-candidates`, () =>
				HttpResponse.json(factory.connection([factory.matchCandidate()])),
			),
			http.post(`${BASE_URL}/v1/admin/media/:id/match`, () => {
				held.title = {
					...held.title,
					status: "pending",
					pinned_ref: "tmdb:329865",
					pin_source: "admin",
				};
				return HttpResponse.json(held.title, { status: 202 });
			}),
			http.delete(`${BASE_URL}/v1/admin/media/:id/match`, () => {
				held.title = { ...held.title, pinned_ref: null, pin_source: null };
				return new HttpResponse(null, { status: 204 });
			}),
			http.put(
				`${BASE_URL}/v1/admin/media/:id/enrichment/locks`,
				async ({ request }) => {
					const { locked_fields } =
						(await request.json()) as components["schemas"]["SetFieldLocksRequest"];
					held.title = { ...held.title, locked_fields };
					return HttpResponse.json(held.title);
				},
			),
		);
		return held;
	}

	it("tells two titles of one name apart by their libraries and paths", async () => {
		serveAdmin();
		const [first, second] = ["Asian films/20/20.mkv", "20.2024/20.mkv"].map(
			(path, i) =>
				factory.mediaEnrichment({
					media_id: `media-${i}`,
					title: "20",
					year: null,
					files: [factory.titleFile({ file_id: `file-${i}`, path })],
				}),
		);
		server.use(
			http.get(`${BASE_URL}/v1/admin/enrichment`, () =>
				HttpResponse.json(factory.countedConnection([first, second])),
			),
			http.get(`${BASE_URL}/v1/admin/media/media-1/enrichment`, () =>
				HttpResponse.json(second),
			),
		);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/admin?tab=metadata");

		expect(
			await screen.findByRole("button", {
				name: /20.*Films: Asian films\/20\/20\.mkv/,
			}),
		).toBeInTheDocument();
		await user.click(
			screen.getByRole("button", { name: /Films: 20\.2024\/20\.mkv/ }),
		);

		const title = await screen.findByRole("region", { name: "Title" });
		expect(title).toHaveTextContent("Films: 20.2024/20.mkv");
		expect(getLocation()).toBe("/admin?tab=metadata&media=media-1");
	});

	it("names a long show's first files on its row and all of them on its page", async () => {
		const files = Array.from({ length: 8 }, (_, i) =>
			factory.titleFile({ file_id: `file-${i}`, path: `Dark/E${i + 1}.mkv` }),
		);
		serveAdmin();
		serveTitle({ title: "Dark", kind: "show", files, file_count: 8 });
		const user = userEvent.setup();
		renderRoute("/admin?tab=metadata");

		const row = await screen.findByRole("button", { name: /Dark/ });
		expect(row).toHaveTextContent("Dark/E5.mkv");
		expect(row).not.toHaveTextContent("Dark/E6.mkv");
		expect(row).toHaveTextContent("and 3 more");
		await user.click(row);

		const title = await screen.findByRole("region", { name: "Title" });
		expect(title).toHaveTextContent("8 files");
		expect(title).toHaveTextContent("Dark/E8.mkv");
		expect(title).not.toHaveTextContent("more");
	});

	it("searches, fixes the match, and shows the title once it is fetched", async () => {
		const requests = recordRequests();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => true),
		);
		serveAdmin();
		const held = serveTitle();
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/admin?tab=metadata");

		await user.click(
			await screen.findByRole("button", { name: /Arival \(2016\)/ }),
		);
		expect(getLocation()).toBe(`/admin?tab=metadata&media=${MEDIA_ID}`);

		await user.type(await screen.findByLabelText("Search for"), "Arrival");
		await user.type(screen.getByRole("textbox", { name: "Year" }), "x2016");
		await user.click(screen.getByRole("button", { name: "Search" }));
		await user.click(
			await screen.findByRole("button", { name: "Pick Arrival (2016)" }),
		);

		expect(
			await screen.findByText("Pinned to tmdb:329865 by an administrator"),
		).toBeInTheDocument();
		expect(screen.getByText("Movie · Pending")).toBeInTheDocument();
		const [search] = requests.matching("GET", `${TITLE_PATH}/match-candidates`);
		expect(Object.fromEntries(search.query)).toEqual({
			query: "Arrival",
			year: "2016",
		});
		expect(
			requests.matching("POST", `${TITLE_PATH}/match`).map((r) => r.body),
		).toEqual([{ external_ref: "tmdb:329865" }]);

		// The worker fetches it later, and the stream says when.
		held.title = { ...held.title, title: "Arrival", status: "enriched" };
		FakeEventSource.current().send(
			factory.adminEvent({
				category: "enrichment",
				enrichment: { media_id: MEDIA_ID, kind: "movie", status: "enriched" },
			}),
		);
		expect(
			await screen.findByRole("heading", { name: "Arrival (2016)" }),
		).toBeInTheDocument();
		expect(screen.getByText("Movie · Enriched")).toBeInTheDocument();

		await user.click(screen.getByRole("button", { name: "Back to titles" }));
		expect(getLocation()).toBe("/admin?tab=metadata");
	});

	it("searches by the title's own name and year when none is typed", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveTitle();
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);

		await user.click(await screen.findByRole("button", { name: "Search" }));

		await screen.findByText(/92% match/);
		const [search] = requests.matching("GET", `${TITLE_PATH}/match-candidates`);
		expect([...search.query]).toEqual([]);
	});

	it("changes nothing when picking a candidate is not confirmed", async () => {
		const requests = recordRequests();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => false),
		);
		serveAdmin();
		serveTitle();
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);
		await user.click(await screen.findByRole("button", { name: "Search" }));
		await user.click(await screen.findByRole("button", { name: /^Pick/ }));

		expect(requests.matching("POST", `${TITLE_PATH}/match`)).toEqual([]);
	});

	it.each([
		[
			"no provider is set up",
			() =>
				problem(
					409,
					"No metadata provider is configured",
					"#provider-not-configured",
				),
			"No metadata provider is configured",
		],
		[
			"the provider is down",
			() => problem(502, "upstream 503", "#enrichment-provider-error"),
			"The metadata provider did not answer. Try again shortly.",
		],
		[
			"nothing is found",
			() => HttpResponse.json(factory.connection([])),
			"No candidates. Try other words or a year.",
		],
	])("says so when %s", async (_, answer, message) => {
		serveAdmin();
		serveTitle();
		server.use(
			http.get(`${BASE_URL}/v1/admin/media/:id/match-candidates`, answer),
		);
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);
		await user.click(await screen.findByRole("button", { name: "Search" }));

		expect(await screen.findByText(message)).toBeInTheDocument();
	});

	it("reports a match the server refuses, and keeps the candidates", async () => {
		vi.stubGlobal(
			"confirm",
			vi.fn(() => true),
		);
		serveAdmin();
		serveTitle();
		server.use(
			http.post(`${BASE_URL}/v1/admin/media/:id/match`, () =>
				problem(409, "Another title has that id", "#external-ref-taken"),
			),
		);
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);
		await user.click(await screen.findByRole("button", { name: "Search" }));
		await user.click(await screen.findByRole("button", { name: /^Pick/ }));

		expect(
			await screen.findByText(
				"The match could not be fixed: Another title has that id",
			),
		).toBeInTheDocument();
		expect(screen.getByRole("button", { name: /^Pick/ })).toBeEnabled();
	});

	it("clears a match an administrator fixed, and offers it for no other", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveTitle({ pinned_ref: "tmdb:1", pin_source: "admin" });
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);

		await user.click(
			await screen.findByRole("button", { name: "Clear fixed match" }),
		);

		expect(await screen.findByText("Matched to nothing")).toBeInTheDocument();
		expect(requests.matching("DELETE", `${TITLE_PATH}/match`)).toHaveLength(1);
		expect(
			screen.queryByRole("button", { name: "Clear fixed match" }),
		).not.toBeInTheDocument();
	});

	it("does not offer to clear an NFO file's pin", async () => {
		serveAdmin();
		serveTitle({ pinned_ref: "tmdb:1", pin_source: "nfo" });
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);

		expect(
			await screen.findByText("Pinned to tmdb:1 by an NFO file"),
		).toBeInTheDocument();
		expect(
			screen.queryByRole("button", { name: "Clear fixed match" }),
		).not.toBeInTheDocument();
	});

	it("saves exactly the ticked locks", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveTitle({ locked_fields: ["year", "poster"] });
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);

		expect(await screen.findByLabelText("Lock Poster")).toBeChecked();
		const save = screen.getByRole("button", { name: "Save locks" });
		expect(save).toBeDisabled();
		await user.click(screen.getByLabelText("Lock Poster"));
		await user.click(screen.getByLabelText("Lock Title"));
		await user.click(save);

		expect(await screen.findByText("Locks saved")).toBeInTheDocument();
		expect(
			requests
				.matching("PUT", `${TITLE_PATH}/enrichment/locks`)
				.map((r) => r.body),
		).toEqual([{ locked_fields: ["title", "year"] }]);
		expect(screen.getByLabelText("Lock Title")).toBeChecked();
		expect(screen.getByLabelText("Lock Poster")).not.toBeChecked();
		expect(save).toBeDisabled();
	});

	it("keeps ticked locks when saving them fails", async () => {
		serveAdmin();
		serveTitle();
		server.use(
			http.put(`${BASE_URL}/v1/admin/media/:id/enrichment/locks`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		const user = userEvent.setup();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);
		await user.click(await screen.findByLabelText("Lock Genres"));
		await user.click(screen.getByRole("button", { name: "Save locks" }));

		expect(
			await screen.findByText(/The locks could not be saved/),
		).toBeInTheDocument();
		expect(screen.getByLabelText("Lock Genres")).toBeChecked();
		expect(screen.getByRole("button", { name: "Save locks" })).toBeEnabled();
	});

	it("offers a show no release date or runtime to lock", async () => {
		serveAdmin();
		serveTitle({ kind: "show" });
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);

		expect(await screen.findByLabelText("Lock Genres")).toBeInTheDocument();
		expect(
			screen.queryByLabelText("Lock Release date"),
		).not.toBeInTheDocument();
		expect(screen.queryByLabelText("Lock Runtime")).not.toBeInTheDocument();
	});

	it("says so when the title does not exist", async () => {
		serveAdmin();
		renderRoute(`/admin?tab=metadata&media=${MEDIA_ID}`);
		expect(await screen.findByText("No title has that id")).toBeInTheDocument();
	});

	it("reads the list again once for a burst of enriched titles", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveTitle();
		renderRoute("/admin?tab=metadata");
		await screen.findByText("Arival (2016)");
		const lists = () => requests.matching("GET", "/v1/admin/enrichment").length;
		expect(lists()).toBe(1);

		vi.useFakeTimers();
		try {
			const stream = FakeEventSource.current();
			for (let n = 0; n < 5; n++) {
				stream.send(
					factory.adminEvent({
						id: `title-${n}`,
						category: "enrichment",
						enrichment: {
							media_id: `media-${n}`,
							kind: "movie",
							status: "enriched",
						},
					}),
				);
			}
			expect(lists()).toBe(1);
			await act(() => vi.advanceTimersByTimeAsync(2_000));
		} finally {
			vi.useRealTimers();
		}
		await waitFor(() => expect(lists()).toBe(2));
	});

	it("shows what was enriched while the stream was down once it reopens", async () => {
		const requests = recordRequests();
		const lists = () => requests.matching("GET", "/v1/admin/enrichment").length;
		let title = factory.mediaEnrichment();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/enrichment`, () =>
				HttpResponse.json(factory.countedConnection([title])),
			),
		);
		renderRoute("/admin?tab=metadata&status=all");
		await screen.findByText("Arival (2016)");
		const stream = FakeEventSource.current();
		stream.open();
		await waitFor(() => expect(lists()).toBe(2));

		stream.drop();
		title = factory.mediaEnrichment({ title: "Arrival", status: "enriched" });
		stream.open();

		expect(await screen.findByText("Arrival (2016)")).toBeInTheDocument();
		expect(lists()).toBe(3);
	});
});

describe("/admin title reports tab", () => {
	it("lists what viewers reported, links each title to its fix-match page, and closes one", async () => {
		const requests = recordRequests();
		serveAdmin();
		let open = [
			factory.titleReport({ note: "It is the 2024 film" }),
			factory.titleReport({
				id: "report-2",
				media_id: "media-2",
				title: "Dark",
				year: null,
				kind: "show",
				reason: "audio_or_subtitles",
				user_name: null,
			}),
		];
		server.use(
			http.get(`${BASE_URL}/v1/admin/reports`, () =>
				HttpResponse.json(factory.countedConnection(open)),
			),
			http.delete(`${BASE_URL}/v1/admin/reports/:id`, ({ params }) => {
				open = open.filter(({ id }) => id !== params.id);
				return new HttpResponse(null, { status: 204 });
			}),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=reports");

		const list = await screen.findByRole("region", { name: "Title reports" });
		const [first, second] = await within(list).findAllByRole("listitem");
		expect(first).toHaveTextContent("Wrong title");
		expect(first).toHaveTextContent("It is the 2024 film");
		expect(first).toHaveTextContent("Grace Hopper");
		expect(
			within(first).getByRole("link", { name: "20 (2009)" }),
		).toHaveAttribute("href", "/admin?tab=metadata&media=media-1");
		expect(second).toHaveTextContent("Audio or subtitles");
		expect(second).toHaveTextContent("Deleted user");

		await user.click(
			screen.getByRole("button", { name: "Close report of 20 (2009)" }),
		);
		await waitFor(() =>
			expect(screen.queryByText("20 (2009)")).not.toBeInTheDocument(),
		);
		expect(screen.getByText("Dark")).toBeInTheDocument();
		expect(screen.getByText("1 open")).toBeInTheDocument();
		expect(
			requests.matching("DELETE", "/v1/admin/reports/report-1"),
		).toHaveLength(1);
	});

	it("says why a report could not be closed, and reads the list again", async () => {
		const requests = recordRequests();
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/reports`, () =>
				HttpResponse.json(factory.countedConnection([factory.titleReport()])),
			),
			http.delete(`${BASE_URL}/v1/admin/reports/:id`, () =>
				problem(404, "no open report report-1", "#title-report-not-found"),
			),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=reports");

		await user.click(
			await screen.findByRole("button", { name: /Close report/ }),
		);
		expect(
			await screen.findByText(
				"The report could not be closed: no open report report-1",
			),
		).toBeInTheDocument();
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/admin/reports")).toHaveLength(2),
		);
	});

	it("steps back to the page before when a later page's last report is closed", async () => {
		const requests = recordRequests();
		serveAdmin();
		let open = [
			factory.titleReport(),
			factory.titleReport({ id: "report-2", title: "Dark", year: null }),
		];
		server.use(
			http.get(`${BASE_URL}/v1/admin/reports`, ({ request }) => {
				const later = new URL(request.url).searchParams.has("after");
				const items = later ? open.slice(1) : open.slice(0, 1);
				return HttpResponse.json(counted(request, items, open.length));
			}),
			http.delete(`${BASE_URL}/v1/admin/reports/:id`, ({ params }) => {
				open = open.filter(({ id }) => id !== params.id);
				return new HttpResponse(null, { status: 204 });
			}),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=reports");

		await screen.findByText("20 (2009)");
		await user.click(screen.getByRole("button", { name: "Next" }));
		await user.click(
			await screen.findByRole("button", { name: "Close report of Dark" }),
		);

		expect(await screen.findByText("20 (2009)")).toBeInTheDocument();
		expect(screen.queryByText("No open reports.")).not.toBeInTheDocument();
		expect(await screen.findByText("1 open")).toBeInTheDocument();
		// The first page is read again, so it no longer offers the one that went.
		await waitFor(() =>
			expect(
				screen.queryByRole("button", { name: "Next" }),
			).not.toBeInTheDocument(),
		);
		expect(
			requests
				.matching("GET", "/v1/admin/reports")
				.map(({ query }) => query.get("after")),
		).toEqual([null, "cursor-1", "cursor-1", null]);
	});

	it("tells a failed read from no reports", async () => {
		serveAdmin();
		server.use(
			http.get(
				`${BASE_URL}/v1/admin/reports`,
				() => problem(500, "boom", "#internal"),
				{ once: true },
			),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=reports");

		expect(
			await screen.findByText("Failed to load reports"),
		).toBeInTheDocument();
		await user.click(screen.getByRole("button", { name: "Retry" }));
		expect(await screen.findByText("No open reports.")).toBeInTheDocument();
	});
});

describe("/admin library report tab", () => {
	it("shows the payload as it would be sent, and what it says", async () => {
		const payload = '{"resourceMetrics": [ {"a":1} ]}\n';
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/library`, () =>
				HttpResponse.json(factory.libraryTelemetryPreview({ payload })),
			),
		);
		renderRoute("/admin?tab=report");

		const sent = await screen.findByRole("region", { name: "Payload" });
		expect(sent.querySelector("pre")?.textContent).toBe(payload);
		expect(sent).toHaveTextContent("application/json");
		expect(screen.getByText(/Not sending/)).toBeInTheDocument();
		expect(screen.getByRole("region", { name: "Library" })).toHaveTextContent(
			"Movies100 to 999",
		);
		expect(
			screen.getByRole("region", { name: "File sizes" }),
		).toHaveTextContent("1 to 4 GiB10,000 or more");
		expect(
			screen.getByRole("region", { name: "Video codecs" }),
		).toHaveTextContent("hevc100 to 999");
	});

	it("names where a configured server sends it", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/library`, () =>
				HttpResponse.json(
					factory.libraryTelemetryPreview({
						destination_configured: true,
						destination_origin: "https://collector.example",
					}),
				),
			),
		);
		renderRoute("/admin?tab=report");
		expect(
			await screen.findByText("Sending to https://collector.example."),
		).toBeInTheDocument();
		// Nothing has been sent or scheduled yet, so neither is claimed.
		expect(screen.queryByText(/Last sent|Next due/)).not.toBeInTheDocument();
	});

	it("says when a report was last sent and when the next is due", async () => {
		const last = "2026-01-02T12:00:00Z";
		const next = "2026-02-03T12:00:00Z";
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/library`, () =>
				HttpResponse.json(
					factory.libraryTelemetryPreview({
						destination_configured: true,
						last_sent_at: last,
						next_send_at: next,
					}),
				),
			),
		);
		renderRoute("/admin?tab=report");

		const day = (iso: string) =>
			new Date(iso).toLocaleDateString(undefined, { dateStyle: "medium" });
		expect(await screen.findByText(/^Last sent/)).toHaveTextContent(day(last));
		expect(screen.getByText(/^Next due/)).toHaveTextContent(day(next));
	});

	it("says so when the report cannot be loaded", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/telemetry/library`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		renderRoute("/admin?tab=report");
		expect(
			await screen.findByText("Failed to load the library report"),
		).toBeInTheDocument();
	});
});

describe("/admin Stacks tab", () => {
	function serveStacks(found: factory.StacksServer | null) {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/stacks`, () =>
				HttpResponse.json<components["schemas"]["StacksConnection"]>({
					server: found,
				}),
			),
		);
	}

	it("says how to connect a server when none is", async () => {
		serveStacks(null);
		renderRoute("/admin?tab=stacks");
		expect(
			await screen.findByRole("link", { name: "How to connect one" }),
		).toHaveAttribute("href", "https://beam.justinchung.net/operate/stacks/");
	});

	it("shows a connected server, both fingerprints, and an old problem as past", async () => {
		const found = factory.stacksServer({
			server_url: "https://10.0.0.2:3000",
			clock_difference_secs: -1,
			last_failure: {
				failed_at: "2026-12-31T12:00:00Z",
				reason: "Stacks did not answer within 15 seconds",
			},
		});
		serveStacks(found);
		renderRoute("/admin?tab=stacks");

		expect(await screen.findByText("Connected")).toBeInTheDocument();
		for (const shown of [
			found.url,
			found.server_url,
			found.own_fingerprint,
			found.fingerprint,
			"1 second behind",
		]) {
			expect(screen.getByText(shown)).toBeInTheDocument();
		}
		expect(screen.getByText(/did not answer/)).toBeInTheDocument();
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();
	});

	it("says why a server is not connected, and that the clocks are too far apart", async () => {
		const reason = "Stacks could not be reached: connection refused";
		serveStacks(
			factory.stacksServer({
				state: "unreachable",
				last_contact_at: null,
				clock_difference_secs: 31,
				last_failure: { failed_at: "2027-01-01T12:00:00Z", reason },
			}),
		);
		renderRoute("/admin?tab=stacks");

		expect(await screen.findByText("Not connected")).toBeInTheDocument();
		const [why, clocks] = screen.getAllByRole("alert");
		expect(why).toHaveTextContent(reason);
		expect(clocks).toHaveTextContent("more than 30 seconds apart");
		expect(screen.getByText("31 seconds ahead")).toBeInTheDocument();
		expect(screen.getByText("None since Beam started")).toBeInTheDocument();
	});

	it("claims nothing about a server that has not been checked", async () => {
		serveStacks(
			factory.stacksServer({
				state: "unchecked",
				checked_at: null,
				last_contact_at: null,
				clock_difference_secs: null,
			}),
		);
		renderRoute("/admin?tab=stacks");
		expect(await screen.findByText("Not checked yet")).toBeInTheDocument();
		expect(screen.getByText("Not known yet")).toBeInTheDocument();
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();
	});

	it("says so when it cannot be read", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}/v1/admin/stacks`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		renderRoute("/admin?tab=stacks");
		expect(
			await screen.findByText("Failed to load the Stacks server"),
		).toBeInTheDocument();
	});
});

describe("/admin upload limits tab", () => {
	const PATH = "/v1/admin/upload-limits";
	const configured = { server_kbps: 20_000, per_user_kbps: 4_000 };
	/** The bounds the API declares, which this server refuses outside of. */
	const { minimum, maximum } = openapi.components.schemas.UploadLimitKbps;

	/** A server that holds its limits, refusing what the real one refuses. */
	function serveLimits(
		inForce: components["schemas"]["UploadLimitSettings"] = configured,
	) {
		let limits = inForce;
		server.use(
			http.get(`${BASE_URL}${PATH}`, () => HttpResponse.json(limits)),
			http.put(`${BASE_URL}${PATH}`, async ({ request }) => {
				const asked = (await request.json()) as typeof limits;
				const errors = Object.entries(asked)
					.filter(
						([, kbps]) => kbps !== null && (kbps < minimum || kbps > maximum),
					)
					.map(([limit]) => ({ pointer: `/${limit}`, detail: "out of range" }));
				if (errors.length > 0) {
					return HttpResponse.json(
						{ type: "about:blank", status: 422, errors },
						{ status: 422 },
					);
				}
				limits = asked;
				return HttpResponse.json(limits);
			}),
			http.delete(`${BASE_URL}${PATH}`, () => {
				limits = configured;
				return HttpResponse.json(limits);
			}),
		);
	}

	const wholeServer = () => screen.findByLabelText("Whole server (Mbit/s)");
	const eachUser = () => screen.findByLabelText("Each user (Mbit/s)");
	const saveButton = () => screen.getByRole("button", { name: "Save limits" });

	it("shows the limits in force and says a change reaches running streams", async () => {
		serveAdmin();
		serveLimits({ server_kbps: 7_500, per_user_kbps: null });
		renderRoute("/admin?tab=uploads");

		expect(await wholeServer()).toHaveValue("7.5");
		expect(await wholeServer()).toHaveAccessibleDescription(
			/In force: 7\.5 Mbit\/s/,
		);
		expect(await eachUser()).toHaveValue("");
		expect(await eachUser()).toHaveAccessibleDescription(/In force: no limit/);
		expect(
			screen.getByText(/A change reaches running streams at once/),
		).toBeInTheDocument();
		// There is nothing to remove, and nothing typed to save.
		expect(
			screen.queryByRole("button", { name: "Remove the per-user limit" }),
		).not.toBeInTheDocument();
		expect(saveButton()).toBeDisabled();
	});

	it("saves the limit typed beside the one left alone", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveLimits();
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await wholeServer());
		await user.type(await wholeServer(), "32.5");
		await user.click(saveButton());

		expect(await screen.findByText("Upload limits saved")).toBeInTheDocument();
		expect(requests.matching("PUT", PATH).map((r) => r.body)).toEqual([
			{ server_kbps: 32_500, per_user_kbps: 4_000 },
		]);
		expect(await wholeServer()).toHaveAccessibleDescription(
			/In force: 32\.5 Mbit\/s/,
		);
		expect(saveButton()).toBeDisabled();
	});

	it("saves a field left blank as no limit", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveLimits();
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await eachUser());
		await user.click(saveButton());

		expect(await screen.findByText("Upload limits saved")).toBeInTheDocument();
		expect(requests.matching("PUT", PATH).map((r) => r.body)).toEqual([
			{ server_kbps: 20_000, per_user_kbps: null },
		]);
	});

	it("removes one limit, keeping the other and what is typed in its field", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveLimits();
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await eachUser());
		await user.type(await eachUser(), "9");
		await user.click(
			screen.getByRole("button", { name: "Remove the whole-server limit" }),
		);

		expect(
			await screen.findByText("Removed the whole-server limit"),
		).toBeInTheDocument();
		expect(requests.matching("PUT", PATH).map((r) => r.body)).toEqual([
			{ server_kbps: null, per_user_kbps: 4_000 },
		]);
		expect(await wholeServer()).toHaveValue("");
		expect(await eachUser()).toHaveValue("9");
	});

	it("returns to the configured limits", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveLimits({ server_kbps: null, per_user_kbps: 8_000 });
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.type(await wholeServer(), "3");
		await user.click(
			screen.getByRole("button", { name: "Use the configured limits" }),
		);

		await waitFor(async () => expect(await wholeServer()).toHaveValue("20"));
		expect(await eachUser()).toHaveValue("4");
		expect(requests.matching("DELETE", PATH)).toHaveLength(1);
		expect(requests.matching("PUT", PATH)).toHaveLength(0);
	});

	it("shows a refused limit at its own field, until it is changed", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveLimits();
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await eachUser());
		await user.type(await eachUser(), String(minimum / 1000 - 0.1));
		await user.click(saveButton());

		await waitFor(async () => expect(await eachUser()).toBeInvalid());
		// The range it names is the one the API declares, as a field reads it.
		expect(await eachUser()).toHaveAccessibleDescription(
			new RegExp(`Enter ${minimum / 1000} to ${maximum / 1000}, or`),
		);
		expect(await wholeServer()).toBeValid();
		expect(requests.matching("PUT", PATH)).toHaveLength(1);
		expect(await eachUser()).toHaveValue("0.4");

		await user.type(await eachUser(), "5");
		expect(await eachUser()).toBeValid();
	});

	it("saves the ends of the range a refusal names", async () => {
		const requests = recordRequests();
		serveAdmin();
		serveLimits();
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await wholeServer());
		await user.type(await wholeServer(), "fast");
		await user.click(saveButton());
		const [, least = "", most = ""] =
			/Enter (\S+) to (\S+), or/.exec(
				(await screen.findByRole("alert")).textContent ?? "",
			) ?? [];
		await user.clear(await wholeServer());
		await user.type(await wholeServer(), least);
		await user.clear(await eachUser());
		await user.type(await eachUser(), most);
		await user.click(saveButton());

		expect(await screen.findByText("Upload limits saved")).toBeInTheDocument();
		expect(requests.matching("PUT", PATH).map((r) => r.body)).toEqual([
			{ server_kbps: minimum, per_user_kbps: maximum },
		]);
	});

	it.each(["fast", "-5", "1,000", "1e3", "9".repeat(400)])(
		"sends nothing for %s, and says so at its field",
		async (text) => {
			const requests = recordRequests();
			serveAdmin();
			serveLimits();
			const user = userEvent.setup();
			renderRoute("/admin?tab=uploads");

			await user.clear(await wholeServer());
			await user.paste(text);
			await user.click(saveButton());

			expect(await wholeServer()).toBeInvalid();
			expect(await eachUser()).toBeValid();
			expect(requests.matching("PUT", PATH)).toHaveLength(0);
		},
	);

	it("keeps what was typed when the server cannot save it", async () => {
		serveAdmin();
		serveLimits();
		server.use(
			http.put(`${BASE_URL}${PATH}`, () => problem(500, "boom", "#internal")),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await wholeServer());
		await user.type(await wholeServer(), "9");
		await user.click(saveButton());

		expect(
			await screen.findByText(/The upload limits could not be saved/),
		).toBeInTheDocument();
		expect(await wholeServer()).toHaveValue("9");
		expect(await wholeServer()).toBeValid();
		expect(saveButton()).toBeEnabled();
	});

	it("keeps the limits and what was typed when the server cannot reset them", async () => {
		serveAdmin();
		serveLimits();
		server.use(
			http.delete(`${BASE_URL}${PATH}`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=uploads");

		await user.clear(await wholeServer());
		await user.type(await wholeServer(), "9");
		await user.click(
			screen.getByRole("button", { name: "Use the configured limits" }),
		);

		expect(
			await screen.findByText(/The upload limits could not be reset/),
		).toBeInTheDocument();
		expect(await wholeServer()).toHaveValue("9");
		expect(await wholeServer()).toHaveAccessibleDescription(
			/In force: 20 Mbit\/s/,
		);
		expect(await eachUser()).toHaveValue("4");
	});

	it("says so when the limits cannot be loaded", async () => {
		serveAdmin();
		server.use(
			http.get(`${BASE_URL}${PATH}`, () => problem(500, "boom", "#internal")),
		);
		renderRoute("/admin?tab=uploads");

		expect(
			await screen.findByText("Failed to load the upload limits"),
		).toBeInTheDocument();
		expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
	});
});
