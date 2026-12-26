import { type Browser, expect, type Page, test } from "@playwright/test";

/**
 * What only a real media element can show of playback: that it resumes where
 * the server says, keeps its moment when the version changes, and goes from
 * one episode to the next in the same player, with the speed, captions and
 * fullscreen the viewer set.
 *
 * The rules behind each step are unit-tested; these prove that the browser's
 * events and the player library's behaviour are what those tests assume. The
 * steps share one session and one viewer's watch state, so they run serially.
 */

const SERVER = "http://localhost:8000";
/** dex/config.yaml's static admin. */
const ADMIN = { email: "admin@beam.localhost", password: "password" };
/** Rendered by `e2e-fixtures` in compose.e2e.yaml: a movie of 60 s in 360p and
 * 240p, and a show of two 30 s episodes. */
const MOVIE = "Two Versions";
const SHOW = "Short Series";

test.describe.configure({ mode: "serial" });

// As in core-loop.e2e.ts: no session bus, so that nothing on the desktop can
// pause the video under test (#581).
test.use({
	launchOptions: {
		env: { ...process.env, DBUS_SESSION_BUS_ADDRESS: "disabled:" },
	},
});

let page: Page;

test.beforeAll(async ({ browser }: { browser: Browser }) => {
	page = await browser.newPage();
	await page.goto("/login");
	await page.getByRole("button", { name: "Sign in with SSO" }).click();
	await page.locator('input[name="login"]').fill(ADMIN.email);
	await page.locator('input[name="password"]').fill(ADMIN.password);
	await page.getByRole("button", { name: "Login" }).click();
	await expect(
		page.getByRole("banner").getByRole("button", { name: "Logout" }),
	).toBeVisible();

	// core-loop.e2e.ts leaves a library over the fixtures; run alone, this
	// makes its own.
	const libraries = await page.request.get(`${SERVER}/v1/libraries`);
	if ((await libraries.json()).items.length === 0) {
		const created = await page.request.post(`${SERVER}/v1/admin/libraries`, {
			headers: { origin: "http://localhost:8080" },
			data: { name: "Playback", root_path: "/videos" },
		});
		expect(created.ok()).toBe(true);
	}
});

test.afterAll(async () => {
	await page.close();
});

/** The media element as it is now. */
function videoState() {
	return page.locator("video").evaluate((el: HTMLVideoElement) => ({
		file: /\/files\/([^/]+)\/stream/.exec(el.currentSrc)?.[1] ?? null,
		time: el.currentTime,
		paused: el.paused,
		rate: el.playbackRate,
		error: el.error?.message ?? null,
	}));
}

/** Wait until the picture is moving, at or past `from` seconds. */
async function expectPlaying(from = 0) {
	await expect(async () => {
		const before = await videoState();
		expect(before).toMatchObject({ paused: false, error: null });
		expect(before.time).toBeGreaterThan(from);
		await page.waitForTimeout(250);
		expect((await videoState()).time).toBeGreaterThan(before.time);
	}).toPass({ timeout: 20_000 });
}

async function seekTo(secs: number) {
	await page.locator("video").evaluate((el: HTMLVideoElement, to: number) => {
		el.currentTime = to;
	}, secs);
}

/** Press one of the player's own shortcuts. */
async function press(key: string) {
	await page.locator("[data-media-player]").focus();
	await page.keyboard.press(key);
}

/** The next position the page sends, once the server has taken it. */
function nextReport() {
	return page
		.waitForResponse(
			(response) =>
				response.request().method() === "PUT" &&
				/\/progress$/.test(new URL(response.url()).pathname) &&
				response.ok(),
		)
		.then((response) => response.request().postDataJSON().position_secs);
}

async function openTitle(title: string) {
	const link = page.getByRole("link", { name: new RegExp(title) }).first();
	await expect(async () => {
		await page.goto("/explore");
		await expect(link).toBeVisible({ timeout: 2_000 });
	}).toPass({ timeout: 60_000 });
	await link.click();
	await expect(
		page.getByRole("heading", { name: title, level: 1 }),
	).toBeVisible();
}

test("a movie resumes where it was paused", async () => {
	await openTitle(MOVIE);
	await expect(page.getByRole("combobox", { name: "Version" })).toBeVisible();
	await press("k");
	await expectPlaying();

	const sought = nextReport();
	await seekTo(20);
	expect(await sought).toBeGreaterThanOrEqual(20);
	await expectPlaying(20);
	const paused = nextReport();
	await press("k");
	const position = await paused;
	expect(position).toBeGreaterThan(20);

	await page.reload();
	await expect(page.getByText(/Resuming from 0:2\d/)).toBeVisible();
	await press("k");
	await expectPlaying(position - 0.5);
	expect((await videoState()).time).toBeLessThan(position + 10);
});

test("another version goes on from the same moment, still playing", async () => {
	await expectPlaying(20);
	const before = await videoState();
	const picker = page.getByRole("combobox", { name: "Version" });
	const other = picker.locator("option", { hasText: "426x240" });
	await picker.selectOption(await other.getAttribute("value"));

	await expect
		.poll(async () => (await videoState()).file)
		.not.toBe(before.file);
	await expectPlaying(before.time - 0.5);
	expect((await videoState()).time).toBeLessThan(before.time + 15);
});

test("a position is kept when the page is left while playing", async () => {
	await seekTo(40);
	await expectPlaying(41);
	const left = (await videoState()).time;
	await page.goto("/");
	await expect
		.poll(async () => {
			const watching = await page.request.get(`${SERVER}/v1/continue-watching`);
			return (await watching.json()).items[0]?.position_secs;
		})
		.toBeGreaterThanOrEqual(left - 0.5);
});

test("a series opened from Continue Watching plays on to its next episode", async () => {
	await openTitle(SHOW);
	await page.getByRole("button", { name: /^1\./ }).click();
	await press("k");
	await expectPlaying();
	const sought = nextReport();
	await seekTo(5);
	await sought;

	await page.goto("/");
	await page
		.getByRole("region", { name: "Continue Watching" })
		.getByRole("link", { name: new RegExp(SHOW) })
		.click();
	await expect(page.getByText(/^Up next: 2\./)).toBeVisible();
	await expect(page.getByText(/Resuming from 0:0\d/)).toBeVisible();
	await press("k");
	await expectPlaying(5);
	const first = (await videoState()).file;

	await press("Shift+>");
	await press("c");
	await press("f");
	const caption = page.locator("[data-media-player]");
	await expect(caption.getByText("Caption of episode 1")).toBeVisible();
	expect((await videoState()).rate).toBe(1.25);
	await expect
		.poll(() => page.evaluate(() => document.fullscreenElement !== null))
		.toBe(true);

	await seekTo(28.5);
	await expect.poll(async () => (await videoState()).file).not.toBe(first);
	await expectPlaying();
	await expect(caption.getByText("Caption of episode 2")).toBeVisible();
	expect((await videoState()).rate).toBe(1.25);
	expect(await page.evaluate(() => document.fullscreenElement !== null)).toBe(
		true,
	);
	await press("f");
});

test("with autoplay off, the next episode waits to be asked for", async () => {
	await page.getByRole("button", { name: /^1\./ }).click();
	await expect(page.getByText(/^Up next: 2\./)).toBeVisible();
	await page.getByRole("checkbox", { name: "Autoplay next episode" }).uncheck();
	await expect.poll(async () => (await videoState()).time).toBeLessThan(1);
	await press("k");
	await expectPlaying();
	const first = (await videoState()).file;

	await seekTo(29);
	const next = page.getByRole("button", { name: "Play next" });
	await expect(next).toBeVisible();
	expect((await videoState()).file).toBe(first);
	await next.click();
	await expect.poll(async () => (await videoState()).file).not.toBe(first);
	await expectPlaying();
});

test("a file that is gone says so, and another version plays instead", async () => {
	// Whichever version the page asks for first is the one that is gone.
	let gone: string | undefined;
	const streams = /\/v1\/files\/([^/]+)\/stream$/;
	await page.route(streams, async (route) => {
		const file = streams.exec(new URL(route.request().url()).pathname)?.[1];
		gone ??= file;
		if (file !== gone) return route.continue();
		return route.fulfill({
			status: 404,
			headers: {
				"access-control-allow-origin": "http://localhost:8080",
				"access-control-allow-credentials": "true",
			},
		});
	});
	await openTitle(MOVIE);
	const notice = page.getByRole("alert");
	await expect(notice).toContainText(
		"This file is no longer available to you.",
	);
	await notice.getByRole("button", { name: /instead$/ }).click();
	await expectPlaying();
	expect((await videoState()).file).not.toBe(gone);
	await page.unroute(streams);
});
