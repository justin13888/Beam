import { type Browser, expect, type Page, test } from "@playwright/test";

/**
 * Two people watching the same film in two browsers (ADR-0028), over the link
 * the test bench calls slow. The rules each player follows are unit-tested;
 * this measures what they come to with real media elements, a real stream of
 * events and two versions of different sizes: how far apart the two pictures
 * are.
 *
 * The steps share one room, so they run serially.
 */

const SERVER = "http://localhost:8000";
/** dex/config.yaml's static users. */
const HOST = "admin@beam.localhost";
const GUEST = "user@beam.localhost";
const PASSWORD = "password";
/** 60 s, in 360p and 240p (compose.e2e.yaml). */
const MOVIE = "Two Versions";
/** What ADR-0028 agrees two viewers in step may be apart. */
const AGREED_DISTANCE_SECS = 1;

/** The rate and delay of the bench's `slow` profile. The browser cannot be
 * told to lose packets or to queue them, so its loss and queue are left out. */
const SLOW_LINK = {
	offline: false,
	latency: 80,
	downloadThroughput: 2_500_000 / 8,
	uploadThroughput: 2_500_000 / 8,
};

test.describe.configure({ mode: "serial" });

// As in core-loop.e2e.ts: no session bus, so that nothing on the desktop can
// pause the video under test (#581).
test.use({
	launchOptions: {
		env: { ...process.env, DBUS_SESSION_BUS_ADDRESS: "disabled:" },
	},
});

let host: Page;
let guest: Page;

async function signIn(browser: Browser, email: string): Promise<Page> {
	const context = await browser.newContext({
		baseURL: "http://localhost:8080",
	});
	const page = await context.newPage();
	await page.goto("/login");
	await page.getByRole("button", { name: "Sign in with SSO" }).click();
	await page.locator('input[name="login"]').fill(email);
	await page.locator('input[name="password"]').fill(PASSWORD);
	await page.getByRole("button", { name: "Login" }).click();
	await expect(
		page.getByRole("banner").getByRole("button", { name: "Logout" }),
	).toBeVisible();
	const devtools = await context.newCDPSession(page);
	await devtools.send("Network.enable");
	await devtools.send("Network.emulateNetworkConditions", SLOW_LINK);
	return page;
}

test.beforeAll(async ({ browser }) => {
	host = await signIn(browser, HOST);
	guest = await signIn(browser, GUEST);

	// core-loop.e2e.ts leaves a library over the fixtures; run alone, this
	// makes its own.
	const libraries = await host.request.get(`${SERVER}/v1/libraries`);
	if ((await libraries.json()).items.length === 0) {
		const created = await host.request.post(`${SERVER}/v1/admin/libraries`, {
			headers: { origin: "http://localhost:8080" },
			data: { name: "Together", root_path: "/videos" },
		});
		expect(created.ok()).toBe(true);
	}
});

test.afterAll(async () => {
	await host.context().close();
	await guest.context().close();
});

/** The media element, and when it was read: both pages run on one computer, so
 * their clocks agree. */
function read(page: Page) {
	return page.locator("video").evaluate((el: HTMLVideoElement) => ({
		secs: el.currentTime,
		paused: el.paused,
		atSecs: (performance.timeOrigin + performance.now()) / 1000,
	}));
}

async function distance(): Promise<number> {
	const [a, b] = await Promise.all([read(host), read(guest)]);
	expect(a.paused).toBe(b.paused);
	const later = a.paused ? 0 : a.atSecs - b.atSecs;
	return Math.abs(a.secs - (b.secs + later));
}

/** Wait until both play, past `from`, then hold them to the agreed distance
 * for five seconds. */
async function expectInStep(from: number) {
	await expect(async () => {
		const before = await Promise.all([read(host), read(guest)]);
		await host.waitForTimeout(250);
		const after = await Promise.all([read(host), read(guest)]);
		for (const n of [0, 1]) {
			expect(before[n].secs).toBeGreaterThan(from);
			expect(after[n].secs).toBeGreaterThan(before[n].secs);
		}
		expect(await distance()).toBeLessThanOrEqual(AGREED_DISTANCE_SECS);
	}).toPass({ timeout: 30_000 });
	for (let sample = 0; sample < 10; sample++) {
		await host.waitForTimeout(500);
		const secs = await distance();
		test.info().annotations.push({
			type: "distance",
			description: `${secs.toFixed(3)} s`,
		});
		expect(secs).toBeLessThanOrEqual(AGREED_DISTANCE_SECS);
	}
}

/** Press one of the player's own shortcuts. */
async function press(page: Page, key: string) {
	await page.locator("[data-media-player]").focus();
	await page.keyboard.press(key);
}

test("one starts a room and the other joins it by its link, on another version", async () => {
	const link = host.getByRole("link", { name: new RegExp(MOVIE) }).first();
	await expect(async () => {
		await host.goto("/explore");
		await expect(link).toBeVisible({ timeout: 5_000 });
	}).toPass({ timeout: 60_000 });
	await link.click();
	await host.getByRole("button", { name: "Watch together" }).click();
	await expect(host).toHaveURL(/\/watch\/[0-9a-f-]{36}$/);

	await guest.goto(new URL(host.url()).pathname);
	await expect(guest.getByText(/They will see your name/)).toBeVisible();
	await guest.getByRole("button", { name: "Join" }).click();
	for (const page of [host, guest]) {
		await expect(
			page.getByRole("list", { name: "People" }).getByRole("listitem"),
		).toHaveCount(2);
	}

	const versions = guest.getByRole("combobox", { name: "Version" });
	// The page times its link before it shows them.
	await expect(versions.locator("option")).toHaveCount(2);
	const hosts = await host
		.getByRole("combobox", { name: "Version" })
		.inputValue();
	const others = await versions
		.locator("option")
		.evaluateAll((options) =>
			options.map((option) => (option as HTMLOptionElement).value),
		);
	await versions.selectOption(others.find((id) => id !== hosts) ?? "");
	await expect(versions).not.toHaveValue(hosts);
});

test("the host plays, and both stay in step", async () => {
	await press(host, "k");
	await expectInStep(0.5);
});

test("the guest seeks, and both go on from there in step", async () => {
	await guest.locator("video").evaluate((el: HTMLVideoElement) => {
		el.currentTime = 35;
	});
	await expectInStep(35);
	expect((await read(host)).secs).toBeLessThan(55);
});

test("the guest pauses, and both stop at the same moment", async () => {
	await press(guest, "k");
	await expect(async () => {
		expect((await read(guest)).paused).toBe(true);
		expect(await distance()).toBeLessThanOrEqual(AGREED_DISTANCE_SECS);
	}).toPass({ timeout: 10_000 });
	await expect(host.getByText("Paused for everyone.")).toBeVisible();
});

test("a guest who may no longer see the film is out, and is told nothing of it", async () => {
	const users = await host.request.get(`${SERVER}/v1/admin/users`);
	const { items } = await users.json();
	const { id } = items.find((user: { email: string }) => user.email === GUEST);
	const access = `${SERVER}/v1/admin/users/${id}/access`;
	const headers = { origin: "http://localhost:8080" };
	const restricted = await host.request.put(access, {
		headers,
		data: { all_libraries: false, library_ids: [] },
	});
	expect(restricted.ok()).toBe(true);
	try {
		await expect(
			guest.getByRole("heading", { name: "There is nothing to join here" }),
		).toBeVisible({ timeout: 20_000 });
		await expect(guest.getByText(MOVIE)).toHaveCount(0);
		await expect(
			host.getByRole("list", { name: "People" }).getByRole("listitem"),
		).toHaveCount(1);
	} finally {
		await host.request.put(access, {
			headers,
			data: { all_libraries: true, library_ids: [] },
		});
	}
});
