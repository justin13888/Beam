import { type Browser, expect, type Page, test } from "@playwright/test";

/**
 * Matroska files played by the page itself: the demuxer in its worker, Media
 * Source Extensions, and a real decoder at the end (ADR-0025).
 *
 * The browser is made to refuse Matroska, WebM included, so that every file
 * here takes that path whatever this Chromium would open by itself. The app is
 * served under the production Content-Security-Policy (`vite.config.ts`), and
 * any violation of it fails the test it happens in.
 */

const SERVER = "http://localhost:8000";
/** dex/config.yaml's static admin. */
const ADMIN = { email: "admin@beam.localhost", password: "password" };
/** Rendered by `e2e-fixtures` in compose.e2e.yaml. */
const FILM = "Matroska Film";
const VP9_FILM = "Nines Film";
const STILL_FILM = "Still Film";
const LONG_FILM = "Long Film";
const BROKEN_FILM = "Broken Film";
const HEADLESS_FILM = "Headless Film";

test.describe.configure({ mode: "serial" });

// As in core-loop.e2e.ts: no session bus, so that nothing on the desktop can
// pause the video under test (#581).
test.use({
	launchOptions: {
		env: { ...process.env, DBUS_SESSION_BUS_ADDRESS: "disabled:" },
	},
});

let page: Page;
const violations: string[] = [];

test.beforeAll(async ({ browser }: { browser: Browser }) => {
	page = await browser.newPage();
	page.on("console", (message) => {
		if (message.text().includes("Content Security Policy")) {
			violations.push(message.text());
		}
	});
	await page.addInitScript(() => {
		const isMatroska = (type: string) => /matroska|webm/.test(type);
		const canPlayType = HTMLMediaElement.prototype.canPlayType;
		HTMLMediaElement.prototype.canPlayType = function (type) {
			return isMatroska(type) ? "" : canPlayType.call(this, type);
		};
		const isTypeSupported = MediaSource.isTypeSupported.bind(MediaSource);
		MediaSource.isTypeSupported = (type) =>
			!isMatroska(type) && isTypeSupported(type);
	});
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

test.afterEach(() => {
	expect(violations).toEqual([]);
});

test.afterAll(async () => {
	await page.close();
});

/** The media element as it is now. */
function videoState() {
	return page.locator("video").evaluate((el: HTMLVideoElement) => ({
		src: el.currentSrc,
		time: el.currentTime,
		duration: el.duration,
		paused: el.paused,
		width: el.videoWidth,
		error: el.error?.message ?? null,
		buffered: Array.from({ length: el.buffered.length }, (_, i) => [
			el.buffered.start(i),
			el.buffered.end(i),
		]),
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

/** The loudest frequency being played, in hertz; 0 for silence. */
function pitch() {
	return page.locator("video").evaluate(async (el: HTMLVideoElement) => {
		const context = new AudioContext();
		const { sampleRate } = context;
		const stream = (
			el as HTMLVideoElement & { captureStream(): MediaStream }
		).captureStream();
		const analyser = context.createAnalyser();
		analyser.fftSize = 8192;
		context.createMediaStreamSource(stream).connect(analyser);
		await context.resume();
		await new Promise((resolve) => setTimeout(resolve, 500));
		const levels = new Uint8Array(analyser.frequencyBinCount);
		analyser.getByteFrequencyData(levels);
		const peak = levels.indexOf(Math.max(...levels));
		const isSilent = levels[peak] < 100;
		await context.close();
		return isSilent ? 0 : (peak * sampleRate) / analyser.fftSize;
	});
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

test("an H.264 and AAC film plays through the page's own demuxer", async () => {
	const requested: string[] = [];
	page.on("request", (request) => requested.push(request.url()));
	await page.goto("/");
	await page.waitForLoadState("networkidle");
	expect(requested.filter((url) => /demux|worker/.test(url))).toEqual([]);

	await openTitle(FILM);
	await press("k");
	await expectPlaying(1);
	const state = await videoState();
	expect(state.src).toMatch(/^blob:/);
	expect(state.width).toBe(640);
	expect(state.duration).toBeCloseTo(60, 0);
	// Its reordered frames are shown when the file says, not two frames later.
	expect(state.buffered[0][0]).toBeLessThan(0.03);
	expect(requested.some((url) => url.endsWith(".wasm"))).toBe(true);
	expect(Math.abs((await pitch()) - 440)).toBeLessThan(30);
});

test("a seek goes forward past what is buffered, and back again", async () => {
	await seekTo(50);
	await expectPlaying(50);
	expect((await videoState()).time).toBeLessThan(58);

	await seekTo(5);
	await expectPlaying(5);
	const state = await videoState();
	expect(state.time).toBeLessThan(15);
	expect(state.buffered).toHaveLength(1);
});

test("a subtitle inside the file is shown, and follows a seek", async () => {
	await press("c");
	const player = page.locator("[data-media-player]");
	await expect(player.getByText(/^Line at (0|10)$/)).toBeVisible();
	// Just before a line: one already under way at the keyframe a seek lands on
	// is not read, which is a limit ADR-0025 records.
	await seekTo(48);
	await expect(player.getByText("Line at 50")).toBeVisible();
	await press("c");
	await expect(player.getByText("Line at 50")).toBeHidden();
});

test("another audio track takes over where the film is", async () => {
	await seekTo(3);
	await expectPlaying(3);
	const audio = page.getByRole("combobox", { name: "Audio" });
	await expect(audio.locator("option", { hasText: "DTS" })).toBeDisabled();
	await audio.selectOption({ index: 1 });
	await expect
		.poll(async () => Math.abs((await pitch()) - 1760), { timeout: 20_000 })
		.toBeLessThan(30);
	await expectPlaying(3);

	// It ends at 20 seconds, which is not the end of the film.
	await seekTo(17);
	await expectPlaying(23);
	await audio.selectOption({ index: 0 });
	await expect
		.poll(async () => Math.abs((await pitch()) - 440), { timeout: 20_000 })
		.toBeLessThan(30);
});

test("the film ends", async () => {
	await seekTo(58);
	await expect
		.poll(() =>
			page.locator("video").evaluate((el: HTMLVideoElement) => el.ended),
		)
		.toBe(true);
});

test("a VP9 and Opus film plays, and seeks", async () => {
	await openTitle(VP9_FILM);
	await press("k");
	await expectPlaying(1);
	expect((await videoState()).src).toMatch(/^blob:/);
	await seekTo(20);
	await expectPlaying(20);
	await seekTo(4);
	await expectPlaying(4);
	expect((await videoState()).time).toBeLessThan(15);
	expect(Math.abs((await pitch()) - 440)).toBeLessThan(30);
});

test("a film whose picture ends first plays its sound to the end", async () => {
	await openTitle(STILL_FILM);
	await press("k");
	await expectPlaying(1);
	await seekTo(3);
	await expectPlaying(10);
	expect(Math.abs((await pitch()) - 440)).toBeLessThan(30);
});

test("what is buffered does not grow with the film", async () => {
	test.setTimeout(120_000);
	await openTitle(LONG_FILM);
	await press("k");
	await expectPlaying(1);
	await page.locator("video").evaluate((el: HTMLVideoElement) => {
		el.playbackRate = 8;
	});
	let widest = 0;
	await expect(async () => {
		const { time, error, buffered } = await videoState();
		expect(error).toBeNull();
		for (const [start, end] of buffered) widest = Math.max(widest, end - start);
		expect(time).toBeGreaterThan(200);
	}).toPass({ timeout: 90_000, intervals: [250] });
	// Thirty seconds either way, and the seconds it is cut in.
	expect(widest).toBeGreaterThan(20);
	expect(widest).toBeLessThan(70);
});

test("a film cut short plays what there is, then says it failed", async () => {
	await openTitle(BROKEN_FILM);
	await press("k");
	await expectPlaying(1);
	const notice = page.getByRole("alert");
	await expect(notice).toContainText("This browser cannot play this file.", {
		timeout: 40_000,
	});

	// Without its index a film is refused at once.
	await openTitle(HEADLESS_FILM);
	await expect(notice).toContainText("This browser cannot play this file.");

	// The page still works: another film opens and plays.
	await openTitle(VP9_FILM);
	await press("k");
	await expectPlaying();
});
