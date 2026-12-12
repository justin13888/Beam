// The load profile of `mise run perf:server` (#524): the four workloads at
// once, against the corpus library while it rescans, held to NFR-308's
// `load_*` bounds.
//
// Concurrency is pinned here, not taken from the environment: a bound is
// only meaningful at the load it was measured at. Only the duration may be
// shortened (BEAM_PERF_LOAD_DURATION), for a quick look; a run held to the
// recorded bounds uses the default.

import { bound } from "./lib/bounds.js";
import { HOSTS, prepare } from "./lib/beam.js";

export { browseOrSearch, keepRescanning, loginChurn, progressWrite, streamSeekStorm } from "./lib/workloads.js";

const DURATION = __ENV.BEAM_PERF_LOAD_DURATION || "3m";

function seconds(duration) {
  const match = /^(\d+)(s|m|h)$/.exec(duration);
  if (!match) throw new Error(`a duration is NNs, NNm or NNh, not ${duration}`);
  return Number(match[1]) * { s: 1, m: 60, h: 3600 }[match[2]];
}

export const options = {
  hosts: HOSTS,
  setupTimeout: "10m",
  // Every request carries its own body back; none is summarised by value.
  discardResponseBodies: false,
  // Every arrival-rate scenario allocates all its VUs up front: a VU started
  // mid-run is initialised while the clock runs, and on a busy host the
  // arrivals that wait for it are dropped -- load the run then never offered.
  scenarios: {
    // Viewers scrubbing through the same film at once.
    stream: { executor: "constant-vus", exec: "streamSeekStorm", vus: 16, duration: DURATION },
    // Browse screens and search boxes, while the corpus rescans.
    catalogue: {
      executor: "constant-arrival-rate",
      exec: "browseOrSearch",
      rate: 20,
      timeUnit: "1s",
      duration: DURATION,
      preAllocatedVUs: 40,
      maxVUs: 40,
    },
    rescan: {
      executor: "per-vu-iterations",
      exec: "keepRescanning",
      vus: 1,
      iterations: 1,
      maxDuration: `${seconds(DURATION) + 60}s`,
    },
    // Devices signing in, refreshing their session and signing out.
    auth: {
      executor: "constant-arrival-rate",
      exec: "loginChurn",
      rate: 30,
      timeUnit: "1m",
      duration: DURATION,
      preAllocatedVUs: 8,
      maxVUs: 8,
    },
    // Players reporting where they are.
    progress: {
      executor: "constant-arrival-rate",
      exec: "progressWrite",
      rate: 20,
      timeUnit: "1s",
      duration: DURATION,
      preAllocatedVUs: 40,
      maxVUs: 40,
    },
  },
  thresholds: {
    "http_req_duration{api:stream_seek}": [`p(95)<${bound("load_stream_seek_p95_ms")}`],
    "http_req_duration{api:browse}": [`p(95)<${bound("load_browse_p95_ms")}`],
    "http_req_duration{api:search}": [`p(95)<${bound("load_search_p95_ms")}`],
    "http_req_duration{scenario:auth,origin:beam}": [`p(95)<${bound("load_auth_p95_ms")}`],
    "http_req_duration{api:progress}": [`p(95)<${bound("load_progress_p95_ms")}`],
    checks: [`rate>=${1 - bound("failed_checks_pct") / 100}`],
    // A scenario that could not keep its arrival rate is load not offered.
    dropped_iterations: [`count<=${bound("dropped_iterations")}`],
  },
};

export function setup() {
  const data = prepare();
  data.rescanForSecs = seconds(DURATION);
  return data;
}
