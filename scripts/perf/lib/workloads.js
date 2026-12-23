// The four workloads #524 names, shared by the load profile and the soak, so
// the soak measures exactly what the load profile does, only for longer.
//
// Each is a scenario's `exec`: it reads what `setup()` found (the stack's
// sessions, the stream file, progress files, search words) and makes the
// requests one person's client would. Every response is checked; a failed
// check fails the run (NFR-308's `failed_checks_pct`).

import { check, sleep } from "k6";
import { Counter } from "k6/metrics";
import {
  VIEWER,
  between,
  get,
  pick,
  scanRunning,
  send,
  signIn,
  startScan,
} from "./beam.js";

const scansStarted = new Counter("beam_scans_started");

// --- Range streams with seek storms ----------------------------------------

const SEEK_BYTES = 256 * 1024;
const READ_BYTES = 1024 * 1024;

function range(data, session, api, offset, length) {
  const { file, size } = data.stream;
  const start = Math.min(Math.floor(offset), size - 1);
  const end = Math.min(start + length, size) - 1;
  const response = get(api, `/v1/files/${file}/stream`, session, {
    headers: { Range: `bytes=${start}-${end}` },
    responseType: "binary",
  });
  check(response, {
    "a range is answered 206": (r) => r.status === 206,
    "a range is answered with exactly its bytes": (r) =>
      r.body !== null && r.body.byteLength === end - start + 1,
  });
}

/**
 * A viewer scrubbing: a burst of seeks to random points, each a small range
 * as a player's probe after a seek is, then a stretch of playback read in
 * player-sized chunks from where the scrub landed.
 */
export function streamSeekStorm(data) {
  const session = pick(data.sessions);
  const size = data.stream.size;
  for (let seek = 0; seek < 8; seek++) {
    range(data, session, "stream_seek", between(0, size - SEEK_BYTES), SEEK_BYTES);
  }
  let at = between(0, size - 4 * READ_BYTES);
  for (let chunk = 0; chunk < 4; chunk++) {
    range(data, session, "stream_read", at, READ_BYTES);
    at += READ_BYTES;
  }
  sleep(between(0.2, 0.8));
}

// --- Browse and search during a rescan --------------------------------------

/** One page of the catalogue, as a browse screen or a search box asks. */
export function browseOrSearch(data) {
  const session = pick(data.sessions);
  if (Math.random() < 0.5) {
    const sort = pick([
      "sort_by=title&sort_order=asc",
      "sort_by=date_added&sort_order=desc",
      "sort_by=year&sort_order=desc",
      "media_type=movie&sort_by=title",
      "media_type=show&sort_by=title",
    ]);
    const first = get("browse", `/v1/media?first=24&${sort}`, session);
    check(first, { "browse answers 200": (r) => r.status === 200 });
    // Half the time, scroll: the next page, by the cursor the first gave.
    const cursor = first.status === 200 ? first.json().page_info.end_cursor : null;
    if (cursor && Math.random() < 0.5) {
      const next = get(
        "browse",
        `/v1/media?first=24&${sort}&after=${encodeURIComponent(cursor)}`,
        session,
      );
      check(next, { "browse answers 200": (r) => r.status === 200 });
    }
  } else {
    const word = pick(data.words);
    // A search box queries as the person types: a prefix, then the word.
    const typed = word.slice(0, Math.max(3, Math.floor(between(3, word.length + 1))));
    const response = get(
      "search",
      `/v1/media?first=24&sort_by=relevance&query=${encodeURIComponent(typed)}`,
      session,
    );
    check(response, { "search answers 200": (r) => r.status === 200 });
  }
}

/**
 * Keep the corpus library scanning for as long as the scenario runs: the
 * full rescan run.sh arranged (every file's mtime moved), and once that
 * finishes, another -- so browse and search never run against an idle
 * indexer.
 */
export function keepRescanning(data) {
  const deadline = Date.now() + data.rescanForSecs * 1000;
  while (Date.now() < deadline) {
    if (!scanRunning(data.admin, data.corpus)) {
      if (startScan(data.admin, data.corpus)) scansStarted.add(1);
    }
    sleep(5);
  }
}

// --- Session login and refresh churn ----------------------------------------

/**
 * A viewer signing in on a device, using the session -- each request slides
 * its idle expiry, which is the server's refresh -- listing their sessions,
 * and signing out, after which the session must be refused.
 */
export function loginChurn() {
  const session = signIn(VIEWER);
  for (let i = 0; i < 3; i++) {
    check(get("me", "/v1/me", session), { "me answers 200": (r) => r.status === 200 });
  }
  check(get("sessions", "/v1/sessions", session), {
    "sessions answers 200": (r) => r.status === 200,
  });
  check(send("POST", "logout", "/v1/logout", session), {
    "logout answers 204": (r) => r.status === 204,
  });
  check(get("me", "/v1/me", session), {
    "a signed-out session is refused": (r) => r.status === 401,
  });
}

// --- Continue-watching progress writes -------------------------------------

/**
 * A player's periodic progress report, and now and then the home screen
 * reading the continue-watching shelf those reports feed.
 */
export function progressWrite(data) {
  const session = pick(data.sessions);
  const file = pick(data.progressFiles);
  // Strictly inside the file: the server refuses a position past its end.
  const position = between(0, file.duration * 0.9);
  const response = send("PUT", "progress", `/v1/files/${file.id}/progress`, session, {
    position_secs: position,
  });
  check(response, { "progress answers 200": (r) => r.status === 200 });
  if (Math.random() < 0.2) {
    check(get("continue_watching", "/v1/continue-watching?first=20", session), {
      "continue-watching answers 200": (r) => r.status === 200,
    });
  }
}
