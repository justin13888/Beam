import { defineConfig, devices } from "@playwright/test";

/**
 * The install test: a browser against Beam as a release's own Compose file runs
 * it. `scripts/install-test.sh` brings that up and says which half to run
 * (`install` or `upgraded`); nothing here serves anything.
 */
export default defineConfig({
	testDir: ".",
	testMatch: "**/*.e2e.ts",
	outputDir: "./.results",
	workers: 1,
	forbidOnly: !!process.env.CI,
	retries: 0,
	reporter: [["list"]],
	timeout: 90_000,
	expect: { timeout: 15_000 },
	use: {
		baseURL: process.env.BEAM_URL,
		trace: "retain-on-failure",
		screenshot: "only-on-failure",
		...devices["Desktop Chrome"],
		// Why: core-loop.e2e.ts.
		launchOptions: {
			env: { ...process.env, DBUS_SESSION_BUS_ADDRESS: "disabled:" },
		},
	},
});
