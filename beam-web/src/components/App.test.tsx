import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { afterEach, describe, expect, it, vi } from "vitest";
import { getContext } from "@/integrations/tanstack-query/root-provider";
import { FakeEventSource, stubEventSource } from "@/test/eventSource";
import * as factory from "@/test/factories";
import {
	BASE_URL,
	meAdminHandler,
	meUnauthenticatedHandler,
} from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

const signInButton = () =>
	screen.findByRole("button", { name: "Sign in with SSO" });

/** The server has forgotten the session: every request is refused. */
function endSession() {
	server.use(
		http.all(`${BASE_URL}/v1/*`, () => problem(401, "Session expired")),
	);
}

/** What this tab hears when another one signs `userId` in, or out. */
function otherTabSigns(userId: string | null) {
	act(() => {
		window.dispatchEvent(
			new StorageEvent("storage", {
				key: "beam:signed-in-user",
				newValue: userId,
			}),
		);
	});
}

describe("a visitor who is not signed in", () => {
	it.each([
		"/",
		"/explore?q=matrix",
		"/libraries",
		"/libraries/lib-1",
		"/media/movie-1?fileId=file-1",
		"/history",
		"/profile",
	])("is sent from %s to sign in, and nothing is asked for", async (page) => {
		const requests = recordRequests();
		server.use(meUnauthenticatedHandler);
		const { getLocation } = renderRoute(page);

		await signInButton();
		const url = new URL(getLocation(), BASE_URL);
		expect(url.pathname).toBe("/login");
		expect(url.searchParams.get("redirect")).toBe(page);
		expect(requests.all().map((r) => r.path)).toEqual(["/v1/me"]);
	});
});

describe("a session that ends while the app is open", () => {
	stubEventSource();

	it("takes the viewer to sign in, and back to the page they were on", async () => {
		const { getLocation, queryClient } = renderHistory();
		await screen.findByText("Arrival");

		endSession();
		await userEvent.click(screen.getByRole("button", { name: "Start over" }));

		await signInButton();
		expect(getLocation()).toBe("/login?redirect=%2Fhistory");
		expect(screen.queryByText("Arrival")).not.toBeInTheDocument();
		// Nothing read for them is left for whoever signs in next.
		expect(queryClient.getQueryCache().getAll()).toEqual([]);
		// Other open tabs hear of it from this going.
		expect(localStorage.getItem("beam:signed-in-user")).toBeNull();

		server.resetHandlers();
		otherTabSigns("user-1");
		await screen.findByRole("heading", { name: "Watch History" });
		expect(getLocation()).toBe("/history");
	});

	it("is noticed when the admin event stream is refused", async () => {
		server.use(meAdminHandler);
		const { queryClient } = getContext();
		const { getLocation } = renderRoute("/admin?tab=logs", { queryClient });
		await screen.findByText("Connecting…");
		// Nothing but the stream is left to find out.
		await waitFor(() => expect(queryClient.isFetching()).toBe(0));

		endSession();
		FakeEventSource.current().refuse();

		await signInButton();
		const url = new URL(getLocation(), BASE_URL);
		expect(url.pathname).toBe("/login");
		expect(url.searchParams.get("redirect")).toBe("/admin?tab=logs");
	});

	it("is not retried by a query, which would only delay saying so", async () => {
		const requests = recordRequests();
		server.use(
			http.get(`${BASE_URL}/v1/history`, () => problem(401, "Expired")),
		);
		renderRoute("/history", getContext());

		await signInButton();
		expect(requests.matching("GET", "/v1/history")).toHaveLength(1);
	});

	it("shows the next person to sign in none of the last one's data", async () => {
		renderHistory();
		await screen.findByText("Arrival");

		server.use(
			http.get(`${BASE_URL}/v1/me`, () =>
				HttpResponse.json(
					factory.user({ id: "user-2", display_name: "Grace" }),
				),
			),
			http.get(`${BASE_URL}/v1/history`, () =>
				HttpResponse.json(factory.countedConnection([])),
			),
		);
		otherTabSigns("user-2");

		await screen.findByText("Hello, Grace");
		expect(await screen.findByText(/Nothing watched yet/)).toBeInTheDocument();
		expect(screen.queryByText("Arrival")).not.toBeInTheDocument();
	});

	/** The history page with one row, over the app's own query client. */
	function renderHistory() {
		server.use(
			http.get(`${BASE_URL}/v1/history`, () =>
				HttpResponse.json(factory.countedConnection([factory.historyItem()])),
			),
		);
		const { queryClient } = getContext();
		return { queryClient, ...renderRoute("/history", { queryClient }) };
	}
});

describe("a sign-out", () => {
	it("drops everything read for the viewer", async () => {
		const { queryClient } = getContext();
		renderRoute("/libraries", { queryClient });
		await screen.findByText("Hello, Test User");
		await waitFor(() =>
			expect(queryClient.getQueryCache().getAll()).not.toEqual([]),
		);

		await userEvent.click(screen.getByRole("button", { name: /logout/i }));

		await signInButton();
		expect(queryClient.getQueryCache().getAll()).toEqual([]);
	});
});

describe("someone already signed in", () => {
	it.each([
		["/login?redirect=%2Fhistory", "/history"],
		["/login", "/"],
		// Sent back to this page, they must still be taken off it.
		["/login?redirect=%2Flogin", "/"],
		// A link anyone could have written must not lead out of the app.
		["/login?redirect=https%3A%2F%2Fevil.test%2F", "/"],
		["/login?redirect=%2F%2Fevil.test%2F", "/"],
		["/login?redirect=%2F%5Cevil.test%2F", "/"],
	])("is taken from %s to %s", async (from, to) => {
		const { getLocation } = renderRoute(from);
		await waitFor(() => expect(getLocation()).toBe(to));
	});
});

describe("a server that does not say who is signed in", () => {
	/** What a proxy says for a server it cannot reach: a page of its own, not
	 * Beam's JSON. */
	const proxyError = (status: number, statusText: string) =>
		HttpResponse.html(`<h1>${status} ${statusText}</h1>`, {
			status,
			statusText,
		});

	it.each([
		["refuses the connection", () => HttpResponse.error()],
		["is answered for with a 502", () => proxyError(502, "Bad Gateway")],
		[
			"is answered for with a 503",
			() => proxyError(503, "Service Unavailable"),
		],
		["says 503 itself", () => problem(503, "down")],
	])("is out of reach, not nobody signed in, when it %s", async (_, answer) => {
		server.use(http.get(`${BASE_URL}/v1/me`, answer));
		const { getLocation } = renderRoute("/history");

		expect(
			await screen.findByRole("heading", {
				name: "Beam can't reach its server",
			}),
		).toBeInTheDocument();
		expect(getLocation()).toBe("/history");

		// Asking again while it is still down changes nothing.
		const requests = recordRequests();
		const tryAgain = screen.getByRole("button", { name: "Try again" });
		await userEvent.click(tryAgain);
		await waitFor(() => expect(tryAgain).toBeEnabled());
		expect(requests.all().map((r) => r.path)).toEqual(["/v1/me"]);
		expect(getLocation()).toBe("/history");

		server.resetHandlers();
		await userEvent.click(tryAgain);
		expect(
			await screen.findByRole("heading", { name: "Watch History" }),
		).toBeInTheDocument();
	});
});

describe("the browser tab", () => {
	it.each([
		["/", "Home · Beam"],
		["/explore", "Explore · Beam"],
		["/libraries", "Libraries · Beam"],
		["/history", "Watch History · Beam"],
		["/profile", "Profile · Beam"],
		["/admin?tab=users", "Admin: Users · Beam"],
		["/no/such/page", "Page not found · Beam"],
	])("is named for %s", async (page, title) => {
		server.use(meAdminHandler);
		renderRoute(page);
		await waitFor(() => expect(document.title).toBe(title));
	});
});

describe("an address no page has", () => {
	it("says so, with a way home", async () => {
		const { getLocation } = renderRoute("/no/such/page");
		await screen.findByRole("heading", { name: "Page not found" });
		await userEvent.click(screen.getByRole("link", { name: "Go to home" }));
		await waitFor(() => expect(getLocation()).toBe("/"));
	});
});

describe("the theme", () => {
	/** A device whose own theme can change, as `setup.ts`'s cannot. */
	function deviceTheme(isDark: boolean) {
		const listeners = new Set<() => void>();
		const query = {
			matches: isDark,
			addEventListener: (_: string, listener: () => void) =>
				listeners.add(listener),
			removeEventListener: (_: string, listener: () => void) =>
				listeners.delete(listener),
		};
		vi.spyOn(window, "matchMedia").mockReturnValue(
			query as unknown as MediaQueryList,
		);
		return (next: boolean) => {
			query.matches = next;
			act(() => {
				for (const listener of listeners) listener();
			});
		};
	}

	const isDark = () => document.documentElement.classList.contains("dark");

	async function pick(theme: string) {
		const user = userEvent.setup();
		await user.click(await screen.findByRole("button", { name: "Open menu" }));
		const drawer = screen.getByRole("dialog");
		await user.selectOptions(
			within(drawer).getByRole("combobox", { name: "Theme" }),
			theme,
		);
	}

	afterEach(() => {
		vi.restoreAllMocks();
	});

	it("follows the device until one is picked", async () => {
		const setDevice = deviceTheme(true);
		renderRoute("/");
		expect(isDark()).toBe(true);
		setDevice(false);
		expect(isDark()).toBe(false);

		await pick("Dark");
		expect(isDark()).toBe(true);
		setDevice(false);
		expect(isDark()).toBe(true);

		await userEvent.selectOptions(
			screen.getByRole("combobox", { name: "Theme" }),
			"Same as device",
		);
		expect(isDark()).toBe(false);
	});

	it("is remembered for the next visit", async () => {
		deviceTheme(true);
		const { unmount } = renderRoute("/");
		await pick("Light");
		unmount();
		document.documentElement.classList.add("dark");

		renderRoute("/");
		expect(isDark()).toBe(false);
	});

	it("follows a choice made in another tab", () => {
		deviceTheme(false);
		renderRoute("/");
		localStorage.setItem("beam:theme", "dark");
		act(() => {
			window.dispatchEvent(new StorageEvent("storage", { key: "beam:theme" }));
		});
		expect(isDark()).toBe(true);
	});
});
