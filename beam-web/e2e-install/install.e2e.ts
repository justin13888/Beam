import { expect, type Page, test } from "@playwright/test";
import { api, IDP } from "./idp";

/** The film scripts/install-test.sh puts in the library. */
const TITLE = "Install Film";
/** Where the first half leaves its session for the second. */
const SESSION = process.env.INSTALL_SESSION ?? "";

/** The client's address, as an operator's proxy sees it. */
const CLIENT = "203.0.113.7";
// What reaches Beam through that proxy when the client also wrote an address of
// its own: the proxy adds the true one last.
test.use({
	extraHTTPHeaders: { "X-Forwarded-For": `198.51.100.9, ${CLIENT}` },
});

/** Open the film from the catalogue and see it play. */
async function play(page: Page) {
	await page.goto("/explore");
	await page.getByRole("link", { name: new RegExp(TITLE) }).click();
	await expect(page.getByRole("heading", { name: TITLE })).toBeVisible();
	await page
		.getByRole("button", { name: /^(Play|Resume)/ })
		.first()
		.click();
	const video = page.locator("video");
	await expect(async () => {
		const state = await video.evaluate((el: HTMLVideoElement) => ({
			time: el.currentTime,
			error: el.error?.message ?? null,
		}));
		expect(state.error).toBeNull();
		expect(state.time).toBeGreaterThan(1);
	}).toPass({ timeout: 30_000 });
}

/** The film's id, as the catalogue lists it. */
async function film(page: Page): Promise<string> {
	await page.goto("/explore");
	const link = page.getByRole("link", { name: new RegExp(TITLE) });
	const href = await link.getAttribute("href");
	return href?.split("/media/")[1]?.split(/[?#]/)[0] ?? "";
}

test("a new install signs in, adds a library and plays a file @install", async ({
	page,
}) => {
	// Pocket ID's own way in without a passkey: a link that works once.
	const { data } = await api("users?search=ada");
	const { token } = await api(`users/${data[0].id}/one-time-access-token`, {
		ttl: "10m",
	});
	await page.goto(`${IDP}/lc/${token}`);
	await page.getByRole("button", { name: "Sign in", exact: true }).click();
	await page
		.getByRole("button", { name: "Stay signed in", exact: true })
		.click();
	// Signed in, and offered a passkey.
	await expect(page).toHaveURL(`${IDP}/signup/add-passkey`);

	await page.goto("/login");
	await page.getByRole("button", { name: "Sign in with SSO" }).click();
	// It asks once whether Beam may know who this is.
	await page.getByRole("button", { name: "Continue to Beam" }).click();
	await expect(
		page.getByRole("banner").getByRole("link", { name: /Hello, / }),
	).toBeVisible();

	const sessions = await page.request.get("/v1/sessions");
	expect((await sessions.json()).items).toEqual([
		expect.objectContaining({ ip: CLIENT }),
	]);
	// The web app's own page answers, not the server's metrics.
	const metrics = await page.request.get("/metrics");
	expect(metrics.headers()["content-type"]).toContain("text/html");

	await page.goto("/libraries");
	await page.getByRole("button", { name: "Add Library" }).click();
	await page.getByLabel("Name").fill("Films");
	await page.getByLabel("Root Path").fill("/videos");
	await page.getByRole("button", { name: "Create", exact: true }).click();
	await expect(page.getByText('Library "Films" created')).toBeVisible();
	await expect(async () => {
		await page.goto("/explore");
		await expect(
			page.getByRole("link", { name: new RegExp(TITLE) }),
		).toBeVisible({ timeout: 2_000 });
	}).toPass({ timeout: 60_000 });

	await play(page);
	const watched = await page.request.put(
		`/v1/media/${await film(page)}/watched`,
		{ headers: { Origin: process.env.BEAM_URL ?? "" } },
	);
	expect(watched.ok(), await watched.text()).toBe(true);
	await page.context().storageState({ path: SESSION });
});

test.describe("after an upgrade", () => {
	test.use({ storageState: SESSION });

	test("the session, the library and what was marked are kept @upgraded", async ({
		page,
	}) => {
		const id = await film(page);
		await expect(
			page.getByRole("banner").getByRole("link", { name: /Hello, / }),
		).toBeVisible();
		const detail = await page.request.get(`/v1/media/${id}`);
		expect((await detail.json()).user_state.played).toBe(true);
		await play(page);
	});
});
