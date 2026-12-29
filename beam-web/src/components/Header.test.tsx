import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import * as factory from "@/test/factories";
import { meAdminHandler, meUnauthenticatedHandler } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

/** The top bar. */
function banner(): Promise<HTMLElement> {
	return screen.findByRole("banner");
}

async function openDrawer(user = userEvent.setup()): Promise<HTMLElement> {
	await user.click(await screen.findByRole("button", { name: "Open menu" }));
	return screen.getByRole("dialog", { name: "Navigation" });
}

describe("Header", () => {
	it("greets a signed-in user and offers logout", async () => {
		renderRoute("/");

		expect(
			await screen.findByText(`Hello, ${factory.user().display_name}`),
		).toBeInTheDocument();
		expect(
			within(await banner()).getByRole("button", { name: /logout/i }),
		).toBeInTheDocument();
		expect(
			within(await banner()).queryByRole("link", { name: /sign in/i }),
		).not.toBeInTheDocument();
	});

	it("offers sign-in instead when there is no session", async () => {
		server.use(meUnauthenticatedHandler);
		renderRoute("/");

		expect(
			await within(await banner()).findByRole("link", { name: /sign in/i }),
		).toHaveAttribute("href", "/login");
		expect(
			within(await banner()).queryByRole("button", { name: /logout/i }),
		).not.toBeInTheDocument();
	});

	it("leads to every page, but not to the admin area for a viewer", async () => {
		renderRoute("/");

		const pages = within(await openDrawer()).getByRole("navigation");
		expect(
			within(pages)
				.getAllByRole("link")
				.map((link) => link.getAttribute("href")),
		).toEqual([
			"/",
			"/explore",
			"/collections",
			"/people",
			"/libraries",
			"/history",
		]);
	});

	it("shows the admin link to an admin, pointing at the logs tab", async () => {
		server.use(meAdminHandler);
		renderRoute("/");

		expect(
			within(await openDrawer()).getByRole("link", { name: "Admin" }),
		).toHaveAttribute("href", "/admin?tab=logs");
	});

	it.each([
		["the top bar", banner],
		["the drawer", openDrawer],
	])(
		"logging out from %s lands on sign-in, with no way back in",
		async (_, place) => {
			const requests = recordRequests();
			const user = userEvent.setup();
			const { getLocation } = renderRoute("/history");
			await screen.findByRole("heading", { name: "Watch History" });

			await user.click(
				within(await place()).getByRole("button", { name: /logout/i }),
			);

			await screen.findByRole("button", { name: "Sign in with SSO" });
			expect(requests.matching("POST", "/v1/logout")).toHaveLength(1);
			expect(getLocation()).toBe("/login");
		},
	);

	describe("the drawer, by keyboard", () => {
		it("holds nothing to tab to while it is closed", async () => {
			renderRoute("/");
			await banner();
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
			expect(
				screen.queryByRole("link", { name: "Explore" }),
			).not.toBeInTheDocument();
		});

		it("takes focus, keeps it, and gives it back on Escape", async () => {
			const user = userEvent.setup();
			const { getLocation } = renderRoute("/");
			const drawer = await openDrawer(user);
			const close = within(drawer).getByRole("button", { name: "Close menu" });
			expect(close).toHaveFocus();

			// Backwards from the first control is the last, and on from that the
			// first again.
			await user.tab({ shift: true });
			const last = document.activeElement;
			expect(drawer).toContainElement(last as HTMLElement);
			expect(last).not.toBe(close);
			await user.tab();
			expect(close).toHaveFocus();

			await user.keyboard("{Escape}");
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
			expect(screen.getByRole("button", { name: "Open menu" })).toHaveFocus();
			expect(getLocation()).toBe("/");
		});

		it("keeps its keys after a click on none of its controls", async () => {
			const user = userEvent.setup();
			renderRoute("/");
			const drawer = await openDrawer(user);
			const heading = within(drawer).getByRole("heading");

			await user.click(heading);
			await user.tab({ shift: true });
			expect(drawer).toContainElement(document.activeElement as HTMLElement);

			await user.click(heading);
			await user.keyboard("{Escape}");
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
			expect(screen.getByRole("button", { name: "Open menu" })).toHaveFocus();
		});

		it("closes once a page is picked", async () => {
			const user = userEvent.setup();
			const { getLocation } = renderRoute("/");
			const drawer = await openDrawer(user);
			await user.click(within(drawer).getByRole("link", { name: "Explore" }));
			await waitFor(() => expect(getLocation()).toBe("/explore"));
			expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
		});
	});
});
