// `mise run docs:remote-check:test`: scripts/remote-check.sh against a stand-in
// for a server and its proxy, right and then wrong in one way at a time. No
// containers, so it runs in CI. What needs a real proxy -- one that buffers, client
// certificates, the guide's own recipes -- is `mise run docs:remote-recipes`.

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const SESSION = "c2VjcmV0LXNlc3Npb24tdmFsdWU";
const NAME = "Secret Film (2024).mkv";
const FILM = new Uint8Array(4 * 1024 * 1024);

const work = mkdtempSync(join(tmpdir(), "remote-check-"));
/** A certificate of its own for `localhost`, good for `hours`. By `openssl ca`,
 * since `openssl req` counts in whole days before OpenSSL 3.4. */
function certificate(name, hours) {
    const dir = join(work, name);
    mkdirSync(dir);
    const [key, request, cert, config] = ["key", "csr", "crt", "conf"].map((end) => join(dir, `it.${end}`));
    writeFileSync(join(dir, "index"), "");
    writeFileSync(
        config,
        `[ca]\ndefault_ca = it\n[it]\ndatabase = ${dir}/index\nnew_certs_dir = ${dir}\nrand_serial = yes\ndefault_md = sha256\npolicy = names\ncopy_extensions = copy\n[names]\ncommonName = supplied\n`,
    );
    // YYMMDDHHMMSSZ
    const end = `${new Date(Date.now() + hours * 3_600_000).toISOString().replace(/\D/g, "").slice(2, 14)}Z`;
    for (const args of [
        `req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj /CN=localhost -addext subjectAltName=DNS:localhost -addext basicConstraints=CA:TRUE -keyout ${key} -out ${request}`,
        `ca -batch -selfsign -notext -config ${config} -keyfile ${key} -enddate ${end} -in ${request} -out ${cert}`,
    ])
        execFileSync("openssl", args.split(" "), { stdio: "pipe" });
    return { key: readFileSync(key), cert: readFileSync(cert), path: cert };
}
const trusted = certificate("trusted", 30 * 24);
const stranger = certificate("stranger", 30 * 24);
const ending = certificate("ending", 1);

// The buffering check waits most of a minute. With this first in PATH it does not.
const impatient = join(work, "impatient");
mkdirSync(impatient);
writeFileSync(join(impatient, "sleep"), "#!/bin/sh\n", { mode: 0o755 });

const page = () => new Response("<!doctype html>", { headers: { "Content-Type": "text/html" } });
const problem = (status) =>
    new Response("{}", { status, headers: { "Content-Type": "application/problem+json" } });

/** A deployment with nothing wrong; a case replaces some of its paths. */
const right = {
    "/v1/health": () => Response.json({ status: "healthy" }),
    "/.well-known/openid-configuration": () => Response.json({ authorization_endpoint: "x" }),
    "/v1/sessions": () => Response.json({ items: [{ current: true, name: "Laptop", ip: "203.0.113.7" }] }),
    "/v1/me": () => Response.json({ id: "u" }),
    "/v1/libraries": () => Response.json({ items: [{ id: "l", name: "Secret Library" }] }),
    "/v1/libraries/l/files": () =>
        Response.json({ items: [{ id: "f", path: NAME, size_bytes: FILM.length }] }),
    "/v1/admin/streams": () => problem(403),
    "/v1/files/f/stream": (request) => {
        const [, from, to] = /^bytes=(\d+)-(\d+)$/.exec(request.headers.get("Range") ?? "");
        return new Response(FILM.subarray(+from, +to + 1), {
            status: 206,
            headers: { "Content-Range": `bytes ${from}-${to}/${FILM.length}` },
        });
    },
};

/** What an administrator with a film of `size` bytes gets: enough for the check to
 * look for buffering. This stand-in sends as fast as it is read, and no faster. */
function large(size) {
    let started = false;
    return {
        "/v1/libraries/l/files": () => Response.json({ items: [{ id: "f", path: NAME, size_bytes: size }] }),
        "/v1/admin/streams": () =>
            Response.json({
                items: started ? [{ id: "s", user_id: "u", device: "Laptop", address: "203.0.113.7" }] : [],
            }),
        "/v1/files/f/stream": (request) => {
            started = true;
            const [, from, to] = /^bytes=(\d+)-(\d+)$/.exec(request.headers.get("Range") ?? "");
            let left = +to - +from + 1;
            const body = new ReadableStream({
                pull(controller) {
                    const piece = FILM.slice(0, Math.min(left, 65536));
                    left -= piece.length;
                    controller.enqueue(piece);
                    if (left === 0) controller.close();
                },
            });
            return new Response(body, {
                status: 206,
                headers: { "Content-Range": `bytes ${from}-${to}/${size}` },
            });
        },
    };
}

// What is wrong, the paths that make it so, the failures it has to print, and
// what to set and which certificate to serve where not the usual.
const cases = [
    ["a right one passes", {}, []],
    [
        "an administrator's passes, and leaves nothing downloading",
        large(256 * 1024 * 1024),
        [],
        { PATH: `${impatient}:${process.env.PATH}` },
    ],
    ["the certificate is about to run out", {}, ["certificate: runs out within two hours"], {}, ending],
    ["Beam is down", { "/v1/health": () => problem(502) }, ["Beam: /v1/health answered 502"]],
    ["/metrics is open", { "/metrics": () => new Response("up 1") }, ["/metrics"]],
    ["/metrics is open and turned off", { "/metrics": () => problem(503) }, ["/metrics"]],
    ["a proxy answers for /metrics itself", { "/metrics": () => new Response("no", { status: 404 }) }, []],
    ["the API document is open", { "/api-doc/openapi.json": () => Response.json({}) }, ["/openapi"]],
    [
        "the provider is private",
        { "/.well-known/openid-configuration": () => problem(502) },
        ["identity provider"],
    ],
    ["another site is where the provider should be", { "/.well-known/openid-configuration": page }, ["identity provider"]],
    ["the session is refused", { "/v1/sessions": () => problem(401) }, ["session"]],
    [
        "Beam sees a proxy on its own machine",
        {
            "/v1/sessions": () =>
                Response.json({ items: [{ current: true, name: "Laptop", ip: "127.0.0.1" }] }),
        },
        ["your address: Beam sees 127.0.0.1"],
    ],
    ["Beam sees somebody else", {}, ["your address"], { BEAM_EXPECT_ADDRESS: "203.0.113.8" }],
    ["a proxy drops Range", { "/v1/files/f/stream": () => new Response(FILM) }, ["byte ranges"]],
    [
        "a proxy sends another part",
        {
            "/v1/files/f/stream": () =>
                new Response(FILM.subarray(0, 2097152), {
                    status: 206,
                    headers: { "Content-Range": `bytes 0-2097151/${FILM.length}` },
                }),
        },
        ["byte ranges"],
    ],
    ["the certificate is nobody's this device knows", {}, ["certificate"], { BEAM_CA: stranger.path }],
];

let failed = false;
function judge(name, problems, output) {
    console.log(`${problems.length ? "FAIL" : "ok  "} ${name}`);
    if (!problems.length) return;
    failed = true;
    console.error(`  ${problems.join("; ")}\n${output}`);
}

async function run(args, env, input) {
    const check = Bun.spawn(["sh", "scripts/remote-check.sh", ...args], {
        env: { PATH: process.env.PATH, ...env },
        stdin: new Blob([input]),
        stdout: "pipe",
        stderr: "pipe",
    });
    const [code, out, err] = await Promise.all([
        check.exited,
        new Response(check.stdout).text(),
        new Response(check.stderr).text(),
    ]);
    return { code, output: out + err };
}

try {
    for (const [name, wrong, wanted, env = {}, served = trusted] of cases) {
        const paths = { ...right, ...wrong };
        const problems = [];
        using server = Bun.serve({
            port: 0,
            hostname: "127.0.0.1",
            tls: { key: served.key, cert: served.cert },
            fetch(request) {
                const { pathname, search } = new URL(request.url);
                if (request.method !== "GET") problems.push(`it sent a ${request.method}`);
                if (search.includes(SESSION)) problems.push("the session is in an address");
                const signedIn = request.headers.get("Cookie") === `__Host-beam_session=${SESSION}`;
                const isPrivate = pathname.startsWith("/v1/") && pathname !== "/v1/health";
                if (isPrivate && !signedIn) return problem(401);
                if (!isPrivate && signedIn) problems.push(`the session was sent to ${pathname}`);
                return (paths[pathname] ?? page)(request);
            },
        });
        const origin = `https://localhost:${server.port}`;
        const started = performance.now();
        const { code, output } = await run(
            ["--signed-in", origin],
            { BEAM_CA: served.path, BEAM_ISSUER: origin, ...env },
            `${SESSION}\n`,
        );
        // `run` reads to the end of the output, which a curl left behind holds open
        // until its own time is up: 50 seconds at least.
        if (performance.now() - started > 30_000) problems.push("it left a download running");
        if (env.PATH && !output.includes("ok    buffering")) problems.push("it did not check for buffering");
        const failures = output.split("\n").filter((line) => line.startsWith("FAIL"));
        if (code !== (wanted.length ? 1 : 0)) problems.push(`it exited ${code}`);
        if (
            failures.length !== wanted.length ||
            wanted.some((start, at) => !failures[at].startsWith(`FAIL  ${start}`))
        )
            problems.push(`it had to fail for ${JSON.stringify(wanted)}`);
        for (const secret of [SESSION, "Secret"])
            if (output.includes(secret)) problems.push(`it printed ${secret}`);
        judge(name, problems, output);
    }

    // Refused before anything is sent.
    for (const [name, args, input] of [
        ["an address without TLS", ["http://localhost"], ""],
        ["a password in the address", ["https://ada:pw@localhost"], ""],
        ["a cookie that would add a line to curl's settings", ["--signed-in", "https://localhost"], 'x"\\nurl = "y\n'],
    ]) {
        const { code, output } = await run(args, {}, input);
        judge(`${name} is refused`, code === 2 ? [] : [`it exited ${code}`], output);
    }
} finally {
    rmSync(work, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
