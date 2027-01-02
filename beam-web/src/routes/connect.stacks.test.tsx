import { screen, waitFor } from "@testing-library/react";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import { BASE_URL, meUnauthenticatedHandler } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type StacksAccountStatus = components["schemas"]["StacksAccountStatus"];

const CONFIRM = "/v1/me/stacks/confirmation";
const BACK = "/connect/stacks#confirmation=the-secret";

function status(linked_at: string | null): StacksAccountStatus {
	return {
		server_url: "https://stacks.example.com",
		link: { account_name: "ada reads", linked_at },
		replaces: null,
	};
}

/** What the server answers the confirmation with, and says of the link later. */
function answerWith(confirmed: StacksAccountStatus, later = confirmed) {
	server.use(
		http.post(`${BASE_URL}${CONFIRM}`, () => HttpResponse.json(confirmed)),
		http.get(`${BASE_URL}/v1/me/stacks`, () => HttpResponse.json(later)),
	);
}

describe("/connect/stacks", () => {
	it("hands over the confirmation once and takes it out of the address", async () => {
		answerWith(status("2023-11-14T22:13:20Z"));
		const requests = recordRequests();
		const { getLocation, history } = renderRoute(BACK);

		expect(
			await screen.findByText(/Your account is connected to/),
		).toHaveTextContent("ada reads");
		expect(getLocation()).toBe("/connect/stacks");
		expect(history.length).toBe(1);
		const sent = requests.matching("POST", CONFIRM);
		expect(sent.map(({ body }) => body)).toEqual([
			{ confirmation: "the-secret" },
		]);
		for (const { url } of requests.all()) {
			expect(url).not.toContain("the-secret");
		}
	});

	it("says that Beam keeps trying while Stacks does not answer", async () => {
		answerWith(status(null));
		renderRoute(BACK);
		expect(await screen.findByText(/Beam keeps trying/)).toBeInTheDocument();
	});

	it("says so when a pending link came to nothing", async () => {
		answerWith(status(null), { ...status(null), link: null });
		renderRoute(BACK);
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"Stacks did not answer in time",
		);
	});

	it("tells a link that was kept from the new one that came to nothing", async () => {
		const kept = status("2023-11-14T22:13:20Z");
		answerWith({ ...status(null), replaces: kept.link }, kept);
		renderRoute(BACK);
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"The new account is not connected",
		);
	});

	it("says why the server refused", async () => {
		server.use(
			http.post(`${BASE_URL}${CONFIRM}`, () =>
				problem(404, "This request has expired", "#stacks-pairing-refused"),
			),
		);
		renderRoute(BACK);
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"This request has expired",
		);
	});

	it.each([
		["#cancelled", /You cancelled on Stacks/],
		["", /start from your profile/],
	])("sends nothing for the fragment %j", async (fragment, text) => {
		const requests = recordRequests();
		const { getLocation } = renderRoute(`/connect/stacks${fragment}`);
		expect(await screen.findByText(text)).toBeInTheDocument();
		await waitFor(() => expect(getLocation()).toBe("/connect/stacks"));
		expect(requests.matching("POST", CONFIRM)).toEqual([]);
	});

	it("keeps the confirmation out of the sign-in's address", async () => {
		server.use(meUnauthenticatedHandler);
		const { getLocation, history } = renderRoute(BACK);
		await waitFor(() =>
			expect(getLocation()).toBe("/login?redirect=%2Fprofile"),
		);
		expect(history.length).toBe(1);
	});
});
