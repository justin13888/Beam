// What every perf:server script shares: where the server is, how a request to
// it is tagged, how a viewer signs in, and how the stack is set up for a run.
//
// Every request to Beam carries an `api` tag naming the operation and
// `origin: beam`, so the thresholds in docs/requirements/non-functional.md
// (NFR-308) select exactly the operations they bound. Dex's own pages --
// which are not Beam's latency -- carry `origin: dex` and are bound by
// nothing.

import http from "k6/http";
import { parseHTML } from "k6/html";
import { sleep } from "k6";

export const BASE_URL = __ENV.BEAM_PERF_BASE_URL || "http://localhost:8080";
export const ISSUER = __ENV.BEAM_PERF_OIDC_ISSUER || "http://dex.beam.localhost:5556/dex";

// The cookie a session is presented as. The server reads the `__Host-` name
// on plain HTTP too, as the generated client sends it.
const SESSION_COOKIE = "__Host-beam_session";

// dex/config.yaml's static users, both with the password "password".
export const ADMIN = { email: "admin@beam.localhost", password: "password" };
export const VIEWER = { email: "user@beam.localhost", password: "password" };

// The libraries scripts/perf/run.sh lays out under BEAM_VIDEO_DIR.
export const CORPUS_ROOT = "corpus";
export const STREAM_ROOT = "stream";

// The title scripts/perf/run.sh renders into the stream library.
export const STREAM_TITLE = "Perf Stream";

// Dex's pages are reached under this name; pinned to loopback so the result
// does not depend on how the host's resolver treats `*.localhost`.
export const HOSTS = { "dex.beam.localhost": "127.0.0.1" };

/** Request parameters for an operation of Beam's, as `session`. */
export function params(api, session, extra = {}) {
  const headers = Object.assign({}, extra.headers || {});
  if (session) {
    headers.Cookie = `${SESSION_COOKIE}=${session}`;
  }
  return Object.assign({}, extra, {
    headers,
    tags: Object.assign({ api, origin: "beam" }, extra.tags || {}),
    redirects: 0,
    // The VU's cookie jar is not the session: every request states its own.
    jar: new http.CookieJar(),
  });
}

/** `GET {BASE_URL}{path}` as `session`, tagged `api`. */
export function get(api, path, session, extra) {
  return http.get(`${BASE_URL}${path}`, params(api, session, extra));
}

/** A JSON request to Beam as `session`, tagged `api`. */
export function send(method, api, path, session, body, extra = {}) {
  const merged = Object.assign({}, extra, {
    headers: Object.assign({ "Content-Type": "application/json" }, extra.headers || {}),
  });
  return http.request(
    method,
    `${BASE_URL}${path}`,
    body === undefined ? null : JSON.stringify(body),
    params(api, session, merged),
  );
}

/** The parsed JSON body of `response`, or a thrown error naming what failed. */
export function json(response, what) {
  if (response.status < 200 || response.status >= 300) {
    throw new Error(`${what}: ${response.status} ${String(response.body).slice(0, 300)}`);
  }
  return response.json();
}

// --- Signing in -------------------------------------------------------------
//
// The RFC 8628 device grant, as a TV client signs in: start it at Beam,
// approve it at Dex's real pages as the person holding the code would, then
// poll Beam for the session. beam-test-support's `idp::Browser` drives the
// same pages from the e2e tier; this is its port to k6.

const MAX_HOPS = 16;

function origin(url) {
  const match = /^([a-z]+:\/\/[^/?#]+)/i.exec(url);
  return match ? match[1] : "";
}

/** `ref` resolved against `base`, for the forms of reference Dex emits. */
function resolve(base, ref) {
  if (/^[a-z]+:\/\//i.test(ref)) return ref;
  if (ref.startsWith("/")) return origin(base) + ref;
  const path = base.split(/[?#]/)[0];
  if (ref.startsWith("?")) return path + ref;
  return path.slice(0, path.lastIndexOf("/") + 1) + ref;
}

function decode(value) {
  return value.replace(/&amp;/g, "&");
}

function location(response) {
  const raw = response.headers.Location || response.headers.location;
  if (!raw) {
    throw new Error(`${response.url} answered ${response.status} with no Location`);
  }
  return resolve(response.url, decode(raw));
}

const issuerPath = ISSUER.replace(/^[a-z]+:\/\/[^/]+/i, "").replace(/\/$/, "");
const deviceCallbackPath = `${issuerPath}/device/callback`;

function pathOf(url) {
  return url.replace(/^[a-z]+:\/\/[^/]+/i, "").split(/[?#]/)[0];
}

function isDex(url) {
  return origin(url) === origin(ISSUER) && pathOf(url).startsWith(issuerPath);
}

/**
 * `url` with the issuer's path restored where Dex dropped it (dexidp/dex#4571,
 * documented in dex/config.yaml) -- a no-op once Dex is fixed.
 */
function onIssuer(url) {
  if (origin(url) !== origin(ISSUER) || pathOf(url) !== "/device/callback") return url;
  return origin(url) + deviceCallbackPath + url.slice(origin(url).length + "/device/callback".length);
}

function dex(method, url, body) {
  return http.request(method, url, body || null, {
    redirects: 0,
    tags: { api: "dex", origin: "dex" },
    jar: new http.CookieJar(),
  });
}

/** Follow Dex from `start`, signing in as `account` where it asks. */
function throughDex(start, account) {
  let at = start;
  for (let hop = 0; hop < MAX_HOPS; hop++) {
    at = onIssuer(at);
    if (!isDex(at) || pathOf(at) === deviceCallbackPath) return at;
    const page = dex("GET", at);
    if (page.status >= 300 && page.status < 400) {
      at = location(page);
      continue;
    }
    if (page.status !== 200) throw new Error(`Dex answered ${at} with ${page.status}`);
    const action = parseHTML(page.body).find("form").first().attr("action");
    if (!action) throw new Error(`Dex served ${at} with no form`);
    const posted = dex("POST", resolve(at, decode(action)), {
      login: account.email,
      password: account.password,
    });
    if (posted.status < 300 || posted.status >= 400) {
      throw new Error(`Dex refused ${account.email}'s password (${posted.status})`);
    }
    at = location(posted);
  }
  throw new Error(`gave up after ${MAX_HOPS} redirects inside Dex`);
}

/** Sign `account` in through the device grant; return the session token. */
export function signIn(account) {
  const started = json(send("POST", "auth_device", "/v1/auth/device", null), "start a device login");
  const pageUrl = started.verification_uri_complete;
  if (!pageUrl) throw new Error("Dex offered no complete verification URI");

  const page = dex("GET", pageUrl);
  if (page.status !== 200) throw new Error(`Dex's device page answered ${page.status}`);
  const doc = parseHTML(page.body);
  const action = doc.find("form").first().attr("action");
  const userCode = doc.find('input[name="user_code"]').first().attr("value");
  const submitted = dex("POST", resolve(pageUrl, decode(action)), { user_code: userCode });
  const finished = throughDex(location(submitted), account);
  if (pathOf(finished) !== deviceCallbackPath) {
    throw new Error(`Dex finished the approval at ${finished}, not its device callback`);
  }
  const accepted = dex("GET", finished);
  if (accepted.status !== 200) throw new Error(`Dex's device callback answered ${accepted.status}`);

  for (let attempt = 0; attempt < 10; attempt++) {
    const poll = send("POST", "auth_device_token", "/v1/auth/device/token", null, {
      device_handle: started.device_handle,
    });
    if (poll.status === 200) return poll.json().session_token;
    if (poll.status !== 202) throw new Error(`polling the device login answered ${poll.status}`);
    // The interval the server names is the one a client must honour.
    sleep(poll.json().interval_secs || 5);
  }
  throw new Error("the approved device login never completed");
}

// --- The stack a run measures ------------------------------------------------

/** Every page of `path` (a connection), concatenated. */
function allPages(api, path, session, first) {
  const items = [];
  let after = null;
  for (;;) {
    const sep = path.includes("?") ? "&" : "?";
    const cursor = after ? `&after=${encodeURIComponent(after)}` : "";
    const page = json(get(api, `${path}${sep}first=${first}${cursor}`, session), `list ${path}`);
    items.push(...page.items);
    if (!page.page_info.has_next_page) return items;
    after = page.page_info.end_cursor;
  }
}

/** The library run.sh named after `root`, if one is. */
function libraryAt(session, root) {
  const libraries = json(get("libraries", "/v1/libraries", session), "list the libraries").items;
  return libraries.find((library) => library.name === root);
}

/** The library rooted at `root`, created if there is none. */
export function ensureLibrary(session, root) {
  const existing = libraryAt(session, root);
  if (existing) return existing.id;
  const created = send("POST", "create_library", "/v1/admin/libraries", session, {
    name: root,
    root_path: root,
  });
  return json(created, `create the library ${root}`).id;
}

/** Start a scan of `library`: true when it started, false when one was running. */
export function startScan(session, library) {
  const response = send("POST", "scan_start", `/v1/admin/libraries/${library}/scan`, session);
  if (response.status === 202) return true;
  if (response.status === 409) return false;
  throw new Error(`start a scan: ${response.status} ${String(response.body).slice(0, 300)}`);
}

/** The latest scan job of `library`, or null before one. */
export function latestScan(session, library) {
  const response = get("scan_status", `/v1/admin/libraries/${library}/scan`, session);
  if (response.status === 404) return null;
  return json(response, "read the scan");
}

/** Whether a scan of `library` is queued or running. */
export function scanRunning(session, library) {
  const job = latestScan(session, library);
  return job !== null && (job.state === "queued" || job.state === "running");
}

/** Wait (bounded by `seconds`) for `library` to have no scan queued or running. */
export function settleScan(session, library, seconds) {
  for (let waited = 0; waited < seconds; waited += 2) {
    if (!scanRunning(session, library)) return;
    sleep(2);
  }
  throw new Error(`a scan of ${library} was still running after ${seconds}s`);
}

/** What one scenario needs to know about the catalogue. */
export function catalogue(session) {
  const movies = allPages("browse", "/v1/media?media_type=movie&sort_by=title", session, 100);
  if (movies.length < 50) {
    throw new Error(`the corpus indexed only ${movies.length} movies; expected its full catalogue`);
  }
  const stream = movies.find((movie) => movie.title && movie.title.original === STREAM_TITLE);
  if (!stream) throw new Error(`browse lists no ${STREAM_TITLE}`);
  const streamSource = json(get("sources", `/v1/media/${stream.id}/sources`, session), "sources")
    .items[0];

  // Progress is written into the first file of a spread of movies, so the
  // writes land on many titles' rows rather than one.
  const progressFiles = [];
  for (let i = 0; i < movies.length && progressFiles.length < 40; i += Math.ceil(movies.length / 40)) {
    const sources = json(get("sources", `/v1/media/${movies[i].id}/sources`, session), "sources")
      .items;
    const playable = sources.find((source) => source.duration_secs && source.duration_secs > 0);
    if (playable) {
      progressFiles.push({ id: playable.file_id, duration: playable.duration_secs });
    }
  }
  if (progressFiles.length < 10) {
    throw new Error(`only ${progressFiles.length} corpus movies have a probed duration`);
  }

  // Search terms: words the catalogue's titles really hold, so a search
  // answers with rows as a person's would, plus prefixes of them.
  const words = new Set();
  for (const movie of movies) {
    for (const word of String(movie.title.original).split(/\s+/)) {
      if (word.length >= 4) words.add(word);
    }
  }
  if (words.size < 10) throw new Error(`the catalogue's titles hold only ${words.size} words`);

  return {
    stream: {
      file: streamSource.file_id,
      size: streamSource.size_bytes,
      duration: streamSource.duration_secs,
    },
    progressFiles,
    words: [...words],
  };
}

// --- Picking --------------------------------------------------------------

export function pick(list) {
  return list[Math.floor(Math.random() * list.length)];
}

export function between(low, high) {
  return low + Math.random() * (high - low);
}

/**
 * What a load or soak run's `setup()` hands its VUs: signed-in sessions of
 * both users -- several of each, as a household's devices are -- the two
 * libraries, and the catalogue facts the workloads pick from.
 */
export function prepare() {
  const admin = signIn(ADMIN);
  const sessions = [admin, signIn(VIEWER), signIn(ADMIN), signIn(VIEWER)];
  const corpus = ensureLibrary(admin, CORPUS_ROOT);
  const stream = ensureLibrary(admin, STREAM_ROOT);
  return Object.assign({ admin, sessions, corpus, stream }, catalogue(admin));
}
