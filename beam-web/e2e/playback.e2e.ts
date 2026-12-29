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

test("the stats follow the film while they are open", async () => {
	const toggle = page.getByRole("button", {
		name: "Stats for nerds",
		exact: true,
	});
	await toggle.click();
	const stats = page.getByRole("region", { name: "Stats for nerds" });
	await expect(stats).toContainText("Original file, opened by the browser");
	await expect(stats).toContainText(/Picture\d+x\d+ in \d+x\d+/);
	const frames = async () =>
		Number(/\d+ of (\d+)/.exec(await stats.innerText())?.[1]);
	const before = await frames();
	expect(before).toBeGreaterThan(0);
	await expect.poll(frames).toBeGreaterThan(before);
	await stats.getByRole("button", { name: "Close stats" }).click();
	await expect(stats).toBeHidden();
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

test("chapters, a skip and scrub previews come with the file, and no sheet before it is looked for", async () => {
	// The server finds these in its own time, so the page is given some at once.
	const sources = /\/v1\/media\/[^/]+\/sources$/;
	const sheets = /\/v1\/files\/[^/]+\/trickplay\/\d+$/;
	await page.route(sources, async (route) => {
		const response = await route.fetch();
		const body = await response.json();
		for (const { parts } of body.items) {
			parts[0].chapters = [
				{ start_ms: 0, end_ms: 30_000, title: "Opening" },
				{ start_ms: 30_000, end_ms: 60_000, title: null },
			];
			parts[0].markers = [{ kind: "intro", start_ms: 10_000, end_ms: 45_000 }];
			parts[0].trickplay = {
				interval_ms: 10_000,
				tile_width: 160,
				tile_height: 90,
				columns: 3,
				rows: 1,
				tile_count: 6,
				sheet_urls: [0, 1].map(
					(sheet) => `/v1/files/${parts[0].file_id}/trickplay/${sheet}`,
				),
			};
		}
		await route.fulfill({ response, json: body });
	});
	const asked: string[] = [];
	await page.route(sheets, async (route) => {
		asked.push(route.request().url().slice(-1));
		await route.fulfill({
			headers: {
				"access-control-allow-origin": "http://localhost:8080",
				"access-control-allow-credentials": "true",
				"cache-control": "private, max-age=3600",
			},
			contentType: "image/svg+xml",
			body: '<svg xmlns="http://www.w3.org/2000/svg" width="480" height="90"/>',
		});
	});

	await openTitle(MOVIE);
	await press("k");
	await expectPlaying();
	// The seek is reported too, and is not to be taken for the skip's report.
	const sought = nextReport();
	await seekTo(12);
	expect(await sought).toBeGreaterThanOrEqual(12);
	const skip = page.getByRole("button", { name: "Skip intro" });
	await expect(skip).toBeVisible();
	expect(asked).toEqual([]);
	const reported = nextReport();
	await skip.press("Enter");
	expect(await reported).toBe(45);
	await expectPlaying(45);
	await expect(skip).toBeHidden();
	expect((await videoState()).time).toBeLessThan(55);

	const slider = page.getByRole("slider", { name: "Seek" });
	const box = await slider.boundingBox();
	if (!box) throw new Error("the seek bar is not on screen");
	const hover = (fraction: number) =>
		page.mouse.move(box.x + box.width * fraction, box.y + box.height / 2);
	await expect(page.locator(".vds-slider-chapter")).toHaveCount(2);
	for (const fraction of [0.1, 0.9, 0.2, 0.8]) await hover(fraction);
	const preview = slider.locator(".vds-slider-preview");
	await expect(preview).toContainText("Chapter 2");
	await expect(preview.locator("img")).toHaveAttribute("src", /trickplay\/1$/);
	await hover(0.1);
	await expect(preview).toContainText("Opening");
	await expect(preview.locator("img")).toHaveAttribute("src", /trickplay\/0$/);
	// A set: routing turns off the browser's cache, which is what keeps a sheet
	// from being fetched again.
	expect(new Set(asked)).toEqual(new Set(["0", "1"]));

	await page.unroute(sources);
	await page.unroute(sheets);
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

test("a connection that drops is ridden out from the same moment", async () => {
	// From the beginning, wherever the steps before left it. The page they leave
	// reports its position as it goes, perhaps after this forgets it.
	await openTitle(MOVIE);
	const id = new URL(page.url()).pathname.split("/").at(-1);
	await expect(async () => {
		const forgotten = await page.request.delete(
			`${SERVER}/v1/media/${id}/progress`,
			{ headers: { origin: "http://localhost:8080" } },
		);
		expect(forgotten.ok()).toBe(true);
		await openTitle(MOVIE);
		await expect(page.locator("video")).toHaveJSProperty("readyState", 4);
		expect((await videoState()).time).toBe(0);
	}).toPass({ timeout: 30_000 });

	const PIECE = 1024 * 1024;
	const streams = /\/v1\/files\/[^/]+\/stream/;
	let isDown = false;
	let isBack = false;
	// The film comes a piece at a time, until the connection goes with most of it
	// still to come. Nothing answers from then on, the player's own question
	// whether the server is there included.
	await page.route(streams, async (route) => {
		const range = /bytes=(\d+)-/.exec(route.request().headers().range ?? "");
		const start = Number(range?.[1] ?? 0);
		if (start >= 3 * PIECE && !isBack) isDown = true;
		if (isDown) return route.abort("connectionfailed");
		if (!range) return route.continue();
		const headers = {
			...route.request().headers(),
			range: `bytes=${start}-${start + PIECE - 1}`,
		};
		return route.fulfill({ response: await route.fetch({ headers }) });
	});
	await page.reload();
	await press("k");
	await expectPlaying();
	const { file } = await videoState();
	await page.locator("video").evaluate((el: HTMLVideoElement) => {
		el.playbackRate = 4;
	});

	await expect(page.getByText("Reconnecting…")).toBeVisible({
		timeout: 40_000,
	});
	const { time } = await videoState();
	expect(time).toBeGreaterThan(5);
	isBack = true;
	isDown = false;
	await expect(page.getByText("Reconnecting…")).toBeHidden({ timeout: 20_000 });
	await expectPlaying(time - 1);
	expect((await videoState()).file).toBe(file);
	await page.locator("video").evaluate((el: HTMLVideoElement) => {
		el.playbackRate = 1;
	});
	await page.unroute(streams);
});
