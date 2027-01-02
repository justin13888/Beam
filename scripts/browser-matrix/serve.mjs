// What runs in the image. `serve.mjs chrome|firefox` measures that browser, prints
// its result as JSON and exits; `serve.mjs serve` waits for browsers elsewhere to
// open the page, and prints each one's.
import { execFileSync, spawn } from "node:child_process";
import { createReadStream, existsSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isResultName } from "./name.mjs";

const PORT = 8139;
const LIMIT_MS = 30 * 60_000;
const mode = process.argv[2];
const output = (program, ...args) => execFileSync(program, args, { encoding: "utf8" }).trim();

const BROWSERS = {
    chrome: {
        version: () => output("google-chrome", "--version"),
        command: (url, profile) => ["google-chrome", "--headless=new", "--no-sandbox",
            "--disable-dev-shm-usage", "--no-first-run", `--user-data-dir=${profile}`,
            "--autoplay-policy=no-user-gesture-required", url],
    },
    firefox: {
        version: () => output("/opt/firefox/firefox", "--version"),
        command: (url, profile) => {
            writeFileSync(join(profile, "user.js"), [
                'user_pref("media.autoplay.default", 0);',
                'user_pref("media.autoplay.blocking_policy", 0);',
                'user_pref("datareporting.policy.dataSubmissionEnabled", false);',
                'user_pref("app.normandy.enabled", false);',
            ].join("\n"));
            return ["/opt/firefox/firefox", "--headless", "--no-remote", "--profile", profile, url];
        },
    },
};
if (mode !== "serve" && !BROWSERS[mode]) {
    console.error("usage: serve.mjs chrome|firefox|serve");
    process.exit(2);
}

/** The machine, which decides as much as the browser does. */
function environment() {
    const os = /^PRETTY_NAME="(.*)"$/m.exec(readFileSync("/etc/os-release", "utf8"))[1];
    return {
        browser: BROWSERS[mode].version(),
        os: `${os}, in a container`,
        architecture: process.arch,
        gpu: existsSync("/dev/dri") ? "present" : "none",
        libavcodec: output("dpkg-query", "-W", "-f=${Version}", "libavcodec61"),
    };
}

const PAGE = {
    "/": ["probe.html", "text/html"],
    "/probe.mjs": ["probe.mjs", "text/javascript"],
    "/cases.mjs": ["cases.mjs", "text/javascript"],
};
const MEDIA_TYPE = { mp4: "video/mp4", mkv: "video/x-matroska", webm: "video/webm" };

/** A file of /media, whole or the range asked for: Safari plays nothing from a
 * server that ignores ranges. */
function sendMedia(name, request, response) {
    const path = join("/media", name);
    if (!existsSync(path)) return response.writeHead(404).end();
    const { size } = statSync(path);
    const headers = { "Content-Type": MEDIA_TYPE[name.split(".").pop()], "Accept-Ranges": "bytes" };
    const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.range ?? "");
    const first = range ? Number(range[1]) : 0;
    const last = range?.[2] ? Math.min(Number(range[2]), size - 1) : size - 1;
    if (first > last) return response.writeHead(416, { "Content-Range": `bytes */${size}` }).end();
    response.writeHead(range ? 206 : 200, {
        ...headers,
        "Content-Length": last - first + 1,
        ...(range && { "Content-Range": `bytes ${first}-${last}/${size}` }),
    });
    createReadStream(path, { start: first, end: last }).on("error", () => response.destroy()).pipe(response);
}

async function body(request) {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    return Buffer.concat(chunks).toString("utf8");
}

/** Prints a measurement as one line of JSON. Where not one file played, the probe
 * is what failed, and there is nothing to report. */
function report(measured) {
    if (!Object.values(measured.results).some(({ outcome }) => outcome === "plays"))
        throw new Error(`no file played at all: ${JSON.stringify(measured.results)}`);
    console.log(JSON.stringify(measured));
}

let finish = () => {};
const server = createServer(async (request, response) => {
    const { pathname, searchParams } = new URL(request.url, "http://probe");
    const media = /^\/media\/([\w-]+\.\w+)$/.exec(pathname);
    if (media) return sendMedia(media[1], request, response);
    // Before the files play, not after: report.mjs cannot save a result without one.
    if (mode === "serve" && ["/", "/result"].includes(pathname) && !isResultName(searchParams.get("name"))) {
        response.writeHead(400, { "Content-Type": "text/plain" });
        return response.end("Name this browser in the address, in a-z, 0-9 and -: /?name=safari-macos\n");
    }
    if (request.method === "POST" && pathname === "/result") {
        try {
            const { userAgent, results } = JSON.parse(await body(request));
            const about = mode === "serve" ? { name: searchParams.get("name") } : { name: `linux-${mode}`, ...environment() };
            report({ date: new Date().toISOString().slice(0, 10), ...about, userAgent, results });
        } catch (error) {
            console.error(error.message);
            response.writeHead(422).end("This measurement is unusable; the server says why.");
            return finish(1);
        }
        response.end("Done. The server has the result.");
        return finish(0);
    }
    if (request.method === "POST" && pathname === "/failed") {
        console.error(await body(request));
        response.end();
        return finish(1);
    }
    const page = PAGE[pathname];
    if (!page) return response.writeHead(404).end();
    response.writeHead(200, { "Content-Type": page[1] }).end(readFileSync(page[0]));
});

server.listen(PORT, () => {
    if (mode === "serve") {
        console.error(`Open http://<this machine>:${process.env.PUBLISHED_PORT ?? PORT}/?name=safari-macos on the device, and press Start.`);
        return;
    }
    execFileSync("pulseaudio", ["--daemonize=yes", "--exit-idle-time=-1"], { stdio: "ignore" });
    const profile = mkdtempSync(join(tmpdir(), "profile-"));
    const [program, ...args] = BROWSERS[mode].command(`http://localhost:${PORT}/?unattended`, profile);
    const browser = spawn(program, args, { stdio: ["ignore", "ignore", process.env.PROBE_DEBUG ? "inherit" : "ignore"] });
    const limit = setTimeout(() => {
        console.error(`${mode} gave no result in ${LIMIT_MS / 60_000} minutes`);
        finish(1);
    }, LIMIT_MS);
    finish = (code) => {
        clearTimeout(limit);
        browser.kill();
        process.exit(code);
    };
    browser.on("exit", (code) => {
        console.error(`${mode} exited with ${code} before it gave a result`);
        process.exit(1);
    });
});
