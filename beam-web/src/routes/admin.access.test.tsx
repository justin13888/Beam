import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import { BASE_URL, meAdminHandler } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type AdminStream = components["schemas"]["AdminStream"];
type AdminProblem = components["schemas"]["AdminProblem"];

beforeEach(() => {
	server.use(meAdminHandler);
	vi.stubGlobal(
		"confirm",
		vi.fn(() => true),
	);
});
afterEach(() => vi.unstubAllGlobals());

function serve<T>(path: string, items: () => T[]) {
	server.use(
		http.get(`${BASE_URL}${path}`, () =>
			HttpResponse.json(factory.connection(items())),
		),
	);
}

const stream: AdminStream = {
	id: "stream-1",
	user_id: "user-2",
	user_name: "Grace Hopper",
	device: "Firefox on Linux",
	address: "203.0.113.7",
	kind: "playback",
	version: { height_class: "fhd", container: "matroska" },
	started_at: "2026-01-01T00:00:00Z",
};

describe("/admin streams tab", () => {
	it("shows who plays what version where, and stops it", async () => {
		const requests = recordRequests();
		let streams = [stream];
		serve("/v1/admin/streams", () => streams);
		server.use(
			http.delete(`${BASE_URL}/v1/admin/streams/:id`, () => {
				streams = [];
				return new HttpResponse(null, { status: 204 });
			}),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=streams");

		const list = await screen.findByRole("list", { name: "Active streams" });
		for (const shown of [
			"Grace Hopper",
			"Firefox on Linux · 203.0.113.7",
			/Playback · 1080p · matroska/,
		]) {
			expect(within(list).getByText(shown)).toBeInTheDocument();
		}
		await user.click(
			screen.getByRole("button", {
				name: "Stop Grace Hopper on Firefox on Linux",
			}),
		);

		expect(await screen.findByText("Nothing is playing.")).toBeInTheDocument();
		expect(
			requests.matching("DELETE", "/v1/admin/streams/stream-1"),
		).toHaveLength(1);
	});

	it("offers a retry when the list cannot be read", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/admin/streams`, () =>
				problem(403, "Administrators only", "#forbidden"),
			),
		);
		const user = userEvent.setup();
		renderRoute("/admin?tab=streams");

		expect(await screen.findByText("Administrators only")).toBeInTheDocument();
		serve("/v1/admin/streams", () => []);
		await user.click(screen.getByRole("button", { name: "Retry" }));
		expect(await screen.findByText("Nothing is playing.")).toBeInTheDocument();
	});
});

describe("/admin problems tab", () => {
	it("lists each problem with a link to its fix, until it is fixed", async () => {
		const missing: AdminProblem = {
			code: "library_missing",
			severity: "critical",
			subject: "Films",
			explanation: "This library's folder cannot be read.",
			help_url: "https://docs.example/#library-missing",
		};
		let problems = [missing];
		serve("/v1/admin/problems", () => problems);
		const user = userEvent.setup();
		renderRoute("/admin?tab=problems");

		const list = await screen.findByRole("list", { name: "Problems" });
		expect(within(list).getByText("Critical")).toBeInTheDocument();
		expect(within(list).getByRole("heading")).toHaveTextContent(
			"A library's folder is missing: Films",
		);
		expect(within(list).getByText(missing.explanation)).toBeInTheDocument();
		expect(within(list).getByRole("link")).toHaveAttribute(
			"href",
			missing.help_url,
		);

		problems = [];
		await user.click(screen.getByRole("button", { name: "Refresh" }));
		expect(await screen.findByText("No problems found.")).toBeInTheDocument();
	});
});

describe("/admin signing a user out", () => {
	function serveUsers() {
		server.use(
			http.get(`${BASE_URL}/v1/admin/users`, () =>
				HttpResponse.json(
					factory.countedConnection([
						factory.adminUser({ id: "user-2", display_name: "Grace Hopper" }),
					]),
				),
			),
		);
	}
	const signOut = { name: "Sign Grace Hopper out everywhere" };

	it("ends every session of theirs once confirmed", async () => {
		const requests = recordRequests();
		serveUsers();
		const user = userEvent.setup();
		renderRoute("/admin?tab=users");

		vi.mocked(confirm).mockReturnValueOnce(false);
		await user.click(await screen.findByRole("button", signOut));
		const sent = () =>
			requests.matching("DELETE", "/v1/admin/users/user-2/sessions");
		expect(sent()).toEqual([]);

		await user.click(screen.getByRole("button", signOut));
		expect(
			await screen.findByText('Signed "Grace Hopper" out everywhere'),
		).toBeInTheDocument();
		expect(sent()).toHaveLength(1);
	});

	it("offers to sign in again only when that is what is missing", async () => {
		serveUsers();
		const refusal = (code: string) =>
			server.use(
				http.delete(`${BASE_URL}/v1/admin/users/:id/sessions`, () =>
					problem(403, `Refused as ${code}`, code),
				),
			);
		const user = userEvent.setup();
		renderRoute("/admin?tab=users");

		refusal("#forbidden");
		await user.click(await screen.findByRole("button", signOut));
		expect(await screen.findByText(/Refused as #forbidden/)).toBeVisible();
		expect(screen.queryByRole("button", { name: "Sign in again" })).toBeNull();

		refusal("#recent-sign-in-required");
		await user.click(screen.getByRole("button", signOut));
		await waitFor(() =>
			expect(
				screen.getByRole("button", { name: "Sign in again" }),
			).toBeInTheDocument(),
		);
	});
});
