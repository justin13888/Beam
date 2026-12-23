// Bring a fresh stack to where a run starts: both libraries created and
// their first scans finished, so the catalogue the workloads read is whole.
//
// Run by scripts/perf/run.sh before the load profile and the soak. It sends
// no load and enforces no bound; a failure here is a broken stack, not a
// slow one, and aborts the run.

import exec from "k6/execution";
import {
  ADMIN,
  CORPUS_ROOT,
  HOSTS,
  STREAM_ROOT,
  ensureLibrary,
  latestScan,
  settleScan,
  signIn,
} from "./lib/beam.js";

// The first scan of the corpus took 430 s on a CI runner (#523); a loaded
// host is slower.
const FIRST_SCAN_BOUND_SECS = 2400;

export const options = {
  hosts: HOSTS,
  scenarios: {
    setup: { executor: "shared-iterations", vus: 1, iterations: 1, maxDuration: "45m" },
  },
};

export default function () {
  try {
    const admin = signIn(ADMIN);
    for (const root of [STREAM_ROOT, CORPUS_ROOT]) {
      const library = ensureLibrary(admin, root);
      settleScan(admin, library, FIRST_SCAN_BOUND_SECS);
      const job = latestScan(admin, library);
      if (!job || job.state !== "succeeded") {
        throw new Error(`the first scan of ${root} ended ${job ? job.state : "unstarted"}`);
      }
      console.log(`${root}: ${JSON.stringify(job.progress)}`);
    }
  } catch (error) {
    exec.test.abort(`setting up the stack failed: ${error}`);
  }
}
