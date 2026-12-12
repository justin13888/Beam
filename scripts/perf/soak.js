// The soak of `mise run perf:server` (#524): the same four workloads at a
// steady, lighter rate for 30 minutes, while a sampler reads the server's
// own `/metrics` and holds it to NFR-308's `soak_*` bounds:
//
//   * resident memory flat -- where it ends against where it stood once warm;
//   * no file-descriptor growth, by the same comparison;
//   * no database pool exhaustion -- no acquire ever timed out, and the pool
//     never sampled with every connection in use past its bound.
//
// "Warm" is the median of the first minute of samples after the warm-up
// (the first sixth of the soak, at most five minutes): allocators, caches
// and the pool fill early, and growth past that is what a leak looks like.
// "End" is the median of the last minute, so one sample caught mid-burst
// cannot fail or pass the run alone.
//
// BEAM_PERF_SOAK_DURATION shortens it for a quick look; a run held to the
// recorded bounds is the 30-minute default.

import http from "k6/http";
import { check, sleep } from "k6";
import { Counter, Gauge, Trend } from "k6/metrics";
import { bound } from "./lib/bounds.js";
import { BASE_URL, HOSTS, prepare, settleScan, startScan } from "./lib/beam.js";
import { sample } from "./lib/prom.js";

export { browseOrSearch, loginChurn, progressWrite, streamSeekStorm } from "./lib/workloads.js";

const DURATION = __ENV.BEAM_PERF_SOAK_DURATION || "30m";
const SAMPLE_EVERY_SECS = 15;
// One minute of samples.
const WINDOW = 4;

function seconds(duration) {
  const match = /^(\d+)(s|m|h)$/.exec(duration);
  if (!match) throw new Error(`a duration is NNs, NNm or NNh, not ${duration}`);
  return Number(match[1]) * { s: 1, m: 60, h: 3600 }[match[2]];
}

const WARMUP_SECS = Math.min(300, seconds(DURATION) / 6);

const MIB = 1024 * 1024;
const rssMib = new Gauge("soak_rss_mib");
const openFds = new Gauge("soak_open_fds");
const rssGrowth = new Gauge("soak_rss_growth_mib");
const fdGrowth = new Gauge("soak_fd_growth");
// A trend, not a gauge: its threshold is on the highest sample, and a k6
// gauge offers only its last.
const poolInUse = new Trend("soak_db_pool_in_use_pct");
// Acquires that timed out since the soak began: a counter's rise, so its
// last value is the soak's total.
const acquireTimeouts = new Gauge("soak_db_acquire_timeouts");
// How many times growth was measured: zero means the soak ended before it
// was warm, and so proved nothing.
const growthMeasured = new Counter("soak_growth_measured");

export const options = {
  hosts: HOSTS,
  setupTimeout: "45m",
  scenarios: {
    stream: { executor: "constant-vus", exec: "streamSeekStorm", vus: 6, duration: DURATION },
    catalogue: {
      executor: "constant-arrival-rate",
      exec: "browseOrSearch",
      rate: 8,
      timeUnit: "1s",
      duration: DURATION,
      preAllocatedVUs: 20,
      maxVUs: 20,
    },
    auth: {
      executor: "constant-arrival-rate",
      exec: "loginChurn",
      rate: 10,
      timeUnit: "1m",
      duration: DURATION,
      preAllocatedVUs: 4,
      maxVUs: 4,
    },
    progress: {
      executor: "constant-arrival-rate",
      exec: "progressWrite",
      rate: 8,
      timeUnit: "1s",
      duration: DURATION,
      preAllocatedVUs: 20,
      maxVUs: 20,
    },
    // A rescan of the corpus every five minutes, as a scheduled scan would.
    rescan: {
      executor: "constant-arrival-rate",
      exec: "periodicRescan",
      rate: 1,
      timeUnit: "5m",
      duration: DURATION,
      preAllocatedVUs: 1,
      maxVUs: 1,
    },
    sampler: { executor: "constant-vus", exec: "sampleMetrics", vus: 1, duration: DURATION },
  },
  thresholds: {
    "http_req_duration{api:stream_seek}": [`p(95)<${bound("soak_stream_seek_p95_ms")}`],
    "http_req_duration{api:browse}": [`p(95)<${bound("soak_browse_p95_ms")}`],
    "http_req_duration{api:search}": [`p(95)<${bound("soak_search_p95_ms")}`],
    "http_req_duration{scenario:auth,origin:beam}": [`p(95)<${bound("soak_auth_p95_ms")}`],
    "http_req_duration{api:progress}": [`p(95)<${bound("soak_progress_p95_ms")}`],
    checks: [`rate>=${1 - bound("failed_checks_pct") / 100}`],
    dropped_iterations: [`count<=${bound("dropped_iterations")}`],
    soak_rss_growth_mib: [`value<=${bound("soak_rss_growth_mib")}`],
    soak_fd_growth: [`value<=${bound("soak_fd_growth")}`],
    soak_db_pool_in_use_pct: [`max<=${bound("soak_db_pool_in_use_peak_pct")}`],
    soak_db_acquire_timeouts: [`value<=${bound("soak_db_acquire_timeouts")}`],
    soak_growth_measured: ["count>=1"],
  },
};

export function setup() {
  const data = prepare();
  // The load profile's rescans may still be running; the soak starts warm
  // from an idle indexer, so its first samples are not a scan's peak.
  settleScan(data.admin, data.corpus, 2400);
  return data;
}

export function periodicRescan(data) {
  startScan(data.admin, data.corpus);
}

// The sampler's own history. Module state is per VU, and the sampler is one
// VU, so this is every sample the soak took.
const history = [];
let started = null;
let timeoutsAtStart = null;

function median(values) {
  const sorted = values.slice().sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
}

export function sampleMetrics() {
  if (started === null) started = Date.now();
  const response = http.get(`${BASE_URL}/metrics`, { tags: { api: "metrics", origin: "beam" } });
  const ok = check(response, { "metrics answers 200": (r) => r.status === 200 });
  if (ok) {
    const text = response.body;
    const rss = sample(text, "process_resident_memory_bytes");
    const fds = sample(text, "process_open_fds");
    const inUse = sample(text, "beam_db_pool_connections", { state: "in_use" });
    const max = sample(text, "beam_db_pool_max");
    const timeouts = sample(text, "beam_db_errors_total", { kind: "acquire_timeout" }) || 0;
    check(null, {
      "metrics carries the process and pool series": () =>
        rss !== null && fds !== null && inUse !== null && max !== null && max > 0,
    });
    if (rss !== null && fds !== null && inUse !== null && max) {
      rssMib.add(rss / MIB);
      openFds.add(fds);
      poolInUse.add((100 * inUse) / max);
      if (timeoutsAtStart === null) timeoutsAtStart = timeouts;
      acquireTimeouts.add(timeouts - timeoutsAtStart);

      if ((Date.now() - started) / 1000 >= WARMUP_SECS) {
        history.push({ rss, fds });
      }
      if (history.length >= 2 * WINDOW) {
        const warm = history.slice(0, WINDOW);
        const end = history.slice(-WINDOW);
        rssGrowth.add(
          (median(end.map((s) => s.rss)) - median(warm.map((s) => s.rss))) / MIB,
        );
        fdGrowth.add(median(end.map((s) => s.fds)) - median(warm.map((s) => s.fds)));
        growthMeasured.add(1);
      }
    }
  }
  sleep(SAMPLE_EVERY_SECS);
}
