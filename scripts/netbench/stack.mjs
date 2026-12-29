// What the bench's clients share: the networks, how a connection is put on one,
// a signed-in session, and how a set of repeats is printed.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { request } from "node:https";
import { cpus, loadavg, release } from "node:os";

export const ORIGIN = process.env.NETBENCH_ORIGIN;
/** The origin the server knows itself by, as a client's address bar and a write's
 * origin have it. */
export const PUBLIC_ORIGIN = process.env.NETBENCH_PUBLIC_ORIGIN;
/** The bench's own certificate, which run.sh made and nothing else trusts. */
const CERTIFICATE = readFileSync(`${process.env.NETBENCH_WORK}/tls/cert.pem`);
export const REPEATS = Number(process.env.BEAM_NETBENCH_REPEATS || 3);
export const TITLES = { mp4: "Netbench MP4", mkv: "Netbench Matroska" };

const every = JSON.parse(readFileSync(new URL("./profiles.json", import.meta.url), "utf8"));
const wanted = (process.env.BEAM_NETBENCH_PROFILES || Object.keys(every).join(",")).split(",");
export const PROFILES = Object.fromEntries(
    wanted.map((name) => {
        if (!every[name]) throw new Error(`no profile ${name}: ${Object.keys(every).join(", ")}`);
        return [name, every[name]];
    }),
);

/** Put everything the proxy sends from now on on `profile`'s network. */
export function shape(profile) {
    const args = profile
        ? [profile.rtt_ms, profile.rate_kbit, profile.loss_percent, profile.queue_ms, 8443]
        : ["none"];
    execFileSync(process.env.NETBENCH_ENGINE, [
        "exec",
        "beam-netbench-shaper",
        "shape",
        ...args.map(String),
    ]);
}

export const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** One request on a connection of its own, over HTTP/1.1. */
export function call(method, path, { session, body, headers = {} } = {}) {
    const started = performance.now();
    return new Promise((resolve, reject) => {
        const sent = request(
            new URL(path, ORIGIN),
            {
                method,
                agent: false,
                ca: CERTIFICATE,
                headers: {
                    origin: PUBLIC_ORIGIN,
                    ...(session && { cookie: `__Host-beam_session=${session}` }),
                    ...(body && { "content-type": "application/json" }),
                    ...headers,
                },
            },
            (response) => {
                const first = performance.now() - started;
                const chunks = [];
                response.on("data", (chunk) => chunks.push(chunk));
                response.on("error", reject);
                response.on("end", () =>
                    resolve({
                        status: response.statusCode,
                        body: Buffer.concat(chunks),
                        first,
                        whole: performance.now() - started,
                    }),
                );
            },
        );
        sent.on("error", reject);
        sent.end(body && JSON.stringify(body));
    });
}

export async function json(method, path, options) {
    const { status, body } = await call(method, path, options);
    if (status < 200 || status > 299) throw new Error(`${method} ${path}: ${status} ${body}`);
    return body.length ? JSON.parse(body) : null;
}

/** Sign in with a code, approving it at Dex's own pages as its static admin. */
export async function signIn() {
    const login = await json("POST", "/v1/auth/device");
    const jar = new Map();
    const visit = async (url, form) => {
        for (let hop = 0; hop < 16; hop++) {
            const response = await fetch(url, {
                method: form ? "POST" : "GET",
                body: form && new URLSearchParams(form),
                redirect: "manual",
                headers: { cookie: [...jar].map((pair) => pair.join("=")).join("; ") },
            });
            for (const cookie of response.headers.getSetCookie()) {
                const [, name, value] = /^([^=]+)=([^;]*)/.exec(cookie);
                jar.set(name, value);
            }
            form = undefined;
            const next = response.headers.get("location");
            if (!next) return { url, status: response.status, page: await response.text() };
            url = new URL(next.replaceAll("&amp;", "&"), url).href;
        }
        throw new Error("Dex redirected for ever");
    };
    const target = ({ url, page }) =>
        new URL(/<form[^>]*action="([^"]*)"/.exec(page)[1].replaceAll("&amp;", "&"), url).href;
    const device = await visit(login.verification_uri_complete);
    const code = new URL(login.verification_uri_complete).searchParams.get("user_code");
    const password = await visit(target(device), { user_code: code });
    const done = await visit(target(password), {
        login: "admin@beam.localhost",
        password: "password",
    });
    if (done.status !== 200) throw new Error(`Dex ended at ${done.url} with ${done.status}`);
    for (let attempt = 0; attempt < 10; attempt++) {
        const poll = await call("POST", "/v1/auth/device/token", {
            body: { device_handle: login.device_handle },
        });
        if (poll.status === 200) return JSON.parse(poll.body).session_token;
        await pause(5000);
    }
    throw new Error("the approved sign-in never completed");
}

/** The bench's titles once both are indexed: `{ mp4: { id, file, size }, mkv }`. */
export async function films(session) {
    for (let attempt = 0; attempt < 60; attempt++) {
        const { items } = await json("GET", "/v1/media?media_type=movie&first=50", { session });
        const found = Object.entries(TITLES).map(([container, title]) => [
            container,
            items.find((item) => item.title.original === title),
        ]);
        if (found.every(([, item]) => item)) {
            const films = {};
            for (const [container, { id }] of found) {
                const sources = await json("GET", `/v1/media/${id}/sources`, { session });
                const [{ file_id: file, size_bytes: size }] = sources.items;
                films[container] = { id, file, size };
            }
            return films;
        }
        await pause(1000);
    }
    throw new Error("the films were never indexed");
}

/** Forget where `film` was stopped, so the next play starts at its beginning. */
export const forget = (session, film) =>
    json("DELETE", `/v1/media/${film.id}/progress`, { session });

/** `median (lowest-highest)` of `values`. */
export function spread(values, digits = 2) {
    const sorted = values.filter((value) => value !== null).sort((a, b) => a - b);
    if (sorted.length < values.length) return `${values.length - sorted.length} of ${values.length} never`;
    const middle = sorted.length / 2;
    const median = (sorted[Math.floor(middle)] + sorted[Math.ceil(middle - 1)]) / 2;
    const [low, high] = [sorted[0], sorted.at(-1)];
    return `${median.toFixed(digits)} (${low.toFixed(digits)}-${high.toFixed(digits)})`;
}

export const describe = (name, { rtt_ms, rate_kbit, loss_percent, queue_ms }) =>
    `${name}: ${rtt_ms} ms round trip, ${rate_kbit / 1000} Mbit/s, ${loss_percent}% loss, ${queue_ms} ms queue`;

export const host = () =>
    `host: ${cpus().length} CPUs (${cpus()[0].model.trim()}), Linux ${release()}, load ${loadavg()[0].toFixed(1)}`;
