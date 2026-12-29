// `mise run perf:network [web|verify]`, over the stack run.sh composed.

import { createRequire } from "node:module";
import {
    call,
    describe,
    films,
    forget,
    host,
    PUBLIC_ORIGIN,
    PROFILES,
    pause,
    REPEATS,
    shape,
    signIn,
    spread,
    TITLES,
} from "./stack.mjs";

const { chromium } = createRequire(new URL("../../beam-web/package.json", import.meta.url))(
    "@playwright/test",
);

/** Seconds played after the first picture, and after the seek. */
const PLAYED = 20;
/** Where the seek goes: past what any player here has read by then. */
const SEEK_TO = 90;

/** What the page notes about its own `<video>`. */
function observe() {
    const refuse = (type) => /matroska|webm/.test(type);
    const canPlayType = HTMLMediaElement.prototype.canPlayType;
    HTMLMediaElement.prototype.canPlayType = function (type) {
        return refuse(type) ? "" : canPlayType.call(this, type);
    };
    const isTypeSupported = MediaSource.isTypeSupported.bind(MediaSource);
    MediaSource.isTypeSupported = (type) => !refuse(type) && isTypeSupported(type);

    // When each picture was shown, and the second of the film it is from.
    globalThis.shown = [];
    const watch = (video) => {
        const next = (now, { mediaTime }) => {
            globalThis.shown.push([performance.now(), mediaTime]);
            video.requestVideoFrameCallback(next);
        };
        video.requestVideoFrameCallback(next);
        video.muted = true;
        // Pressing play as soon as the player would take it.
        video.addEventListener("loadedmetadata", () => video.play(), { once: true });
    };
    const seen = new WeakSet();
    new MutationObserver(() => {
        for (const video of document.querySelectorAll("video")) {
            if (!seen.has(video)) watch(video);
            seen.add(video);
        }
    }).observe(document, { childList: true, subtree: true });
}

/** The pauses of over a quarter of a second between pictures from `since` to
 * `until`, the one still going at the end included. */
function stalls(shown, since, until) {
    const times = [...shown.map(([at]) => at).filter((at) => at > since && at < until), until];
    let last = since;
    const gaps = [];
    for (const at of times) {
        if (at - last > 250) gaps.push(at - last);
        last = at;
    }
    return gaps;
}

/** The Chromium compose.yaml publishes on `port`, once it is up. */
async function connect(port) {
    for (let attempt = 0; ; attempt++) {
        try {
            return await chromium.connect(`ws://127.0.0.1:${port}/`);
        } catch (error) {
            if (attempt === 60) throw error;
            await pause(1000);
        }
    }
}

/** Open a title, watch it, seek and watch again. Seconds, throughout. */
async function play(browser, session, film, title, protocol) {
    const context = await browser.newContext({ baseURL: PUBLIC_ORIGIN, ignoreHTTPSErrors: true });
    try {
        await context.addCookies([
            { name: "__Host-beam_session", value: session, url: PUBLIC_ORIGIN, secure: true },
        ]);
        await context.addInitScript(observe);
        const page = await context.newPage();
        await page.goto("/explore", { timeout: 120_000 });
        const link = page.getByRole("link", { name: new RegExp(title) }).first();
        await link.waitFor({ timeout: 120_000 });
        await page.waitForLoadState("networkidle", { timeout: 120_000 });

        const shown = () => page.evaluate(() => globalThis.shown);
        const now = () => page.evaluate(() => performance.now());
        const picture = async (from) => {
            const handle = await page
                .waitForFunction(
                    (from) => globalThis.shown.find(([, at]) => at >= from)?.[0],
                    from,
                    { timeout: 90_000 },
                )
                .catch(() => null);
            return handle && (await handle.jsonValue());
        };
        const result = { start: null, seek: null, stalls: null, stalled: null };

        const opened = await now();
        await link.click();
        const first = await picture(0);
        if (first === null) return result;
        result.start = (first - opened) / 1000;
        await pause(PLAYED * 1000);
        const sought = await page.evaluate((to) => {
            document.querySelector("video").currentTime = to;
            return performance.now();
        }, SEEK_TO);
        const before = stalls(await shown(), first, sought);

        const resumed = await picture(SEEK_TO - 0.1);
        if (resumed === null) return result;
        result.seek = (resumed - sought) / 1000;
        await pause(PLAYED * 1000);
        const gaps = [...before, ...stalls(await shown(), resumed, await now())];
        result.stalls = gaps.length;
        result.stalled = gaps.reduce((sum, gap) => sum + gap, 0) / 1000;

        const used = await page.evaluate(
            () => performance.getEntriesByType("navigation")[0].nextHopProtocol,
        );
        if (used !== protocol) throw new Error(`the page came over ${used}, not ${protocol}`);
        return result;
    } finally {
        await context.close();
    }
}

/** Whether each profile's network is what it says, by a plain download. */
async function verify(session, film) {
    let bad = 0;
    for (const [name, profile] of Object.entries(PROFILES)) {
        shape(profile);
        const { rtt_ms: rtt, rate_kbit: rate, loss_percent: loss } = profile;
        const answers = [];
        const speeds = [];
        // Eight seconds of the link.
        const bytes = Math.min(film.size, rate * 1000);
        // One slow answer is the host's, not the network's.
        for (let run = 0; run < Math.max(REPEATS, 3); run++) {
            const small = await call("GET", `/v1/files/${film.file}/stream`, {
                session,
                headers: { range: "bytes=0-0" },
            });
            answers.push(small.first);
            const large = await call("GET", `/v1/files/${film.file}/stream`, {
                session,
                headers: { range: `bytes=0-${bytes - 1}` },
            });
            if (large.body.length !== bytes) throw new Error(`${large.body.length} of ${bytes} bytes`);
            speeds.push((bytes * 8) / (large.whole - large.first));
        }
        // TCP's own, TLS 1.3's and the request's: one round trip each.
        const answer = Math.min(...answers);
        const isLate = answer >= 3 * rtt && answer <= 3 * rtt + 120;
        const speed = Math.max(...speeds);
        // A loss is what a sender slows down for, so only the ceiling is known
        // where there is any. Headers take at least 4%.
        const isFast = speed <= rate && (loss > 0 || speed >= rate * 0.8);
        console.log(
            `${isLate && isFast ? "ok   " : "FAIL "} ${describe(name, profile)}\n` +
                `      first byte ${spread(answers, 0)} ms, 3 round trips are ${3 * rtt}; ` +
                `${spread(speeds.map((kbit) => kbit / 1000))} Mbit/s of ${rate / 1000}`,
        );
        if (!isLate || !isFast) bad++;
    }
    shape(null);
    if (bad) throw new Error(`${bad} profiles are not the network they say`);
}

const session = await signIn();
const catalogue = await films(session);
console.log(host());
await verify(session, catalogue.mp4);
if (process.argv[2] === "web") {
    const protocols = (process.env.BEAM_NETBENCH_PROTOCOLS || "h2,http/1.1").split(",");
    console.log(`\nChromium, ${REPEATS} plays each: median (lowest-highest), in seconds\n`);
    console.log("| Network | Protocol | Container | First picture | After a seek | Stalls | Stalled |");
    console.log("|---|---|---|---|---|---|---|");
    for (const [name, profile] of Object.entries(PROFILES)) {
        for (const protocol of protocols) {
            const browser = await connect(protocol === "h2" ? 3000 : 3001);
            for (const [container, film] of Object.entries(catalogue)) {
                const runs = [];
                for (let run = 0; run < REPEATS; run++) {
                    shape(null);
                    await forget(session, film);
                    shape(profile);
                    runs.push(await play(browser, session, film, TITLES[container], protocol));
                }
                const column = (key, digits) => spread(runs.map((run) => run[key]), digits);
                console.log(
                    `| ${name} | ${protocol} | ${container} | ${column("start")} | ${column("seek")} | ${column("stalls", 0)} | ${column("stalled")} |`,
                );
            }
            await browser.close();
        }
    }
    shape(null);
    console.log(`\n${host()}`);
}
