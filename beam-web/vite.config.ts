import { readFileSync } from "node:fs";
import { fileURLToPath, URL } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import { tanstackRouter } from "@tanstack/router-plugin/vite";
import viteReact from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/**
 * The Content-Security-Policy the production image serves the app under, read
 * from the one place that states it (`Containerfile`), for `vite preview`:
 * that is what the browser tests run against, and a policy they did not run
 * under would prove nothing about the one that ships.
 */
function productionPolicy(): string {
	const path = new URL("./Containerfile", import.meta.url);
	const [, policy] =
		/^\s*Content-Security-Policy "(.+)"$/m.exec(readFileSync(path, "utf8")) ??
		[];
	if (!policy) throw new Error("Containerfile states no policy");
	const api = process.env.C_STREAM_SERVER_URL;
	return policy.replaceAll(
		"@API_ORIGIN@",
		api ? ` ${new URL(api).origin}` : "",
	);
}

/** Puts the licences of the WebAssembly libraries (ADR-0027) beside them in the
 * bundle, wherever that is then served or published from. */
function licences(): Plugin {
	const read = (path: string) =>
		readFileSync(new URL(path, import.meta.url), "utf8");
	return {
		name: "licences",
		apply: "build",
		generateBundle() {
			const jassub = JSON.parse(read("./node_modules/jassub/package.json"));
			const sources = {
				"ffmpeg.txt": read("./src/lib/matroska/beam_audio.LICENSE"),
				"jassub.txt": `${jassub.name} ${jassub.version}, ${jassub.license}\n\n${read("./node_modules/jassub/LICENSE")}`,
			};
			for (const [name, source] of Object.entries(sources)) {
				this.emitFile({ type: "asset", fileName: `licenses/${name}`, source });
			}
		},
	};
}

// https://vitejs.dev/config/
export default defineConfig(({ isPreview }) => ({
	preview: isPreview
		? { headers: { "Content-Security-Policy": productionPolicy() } }
		: {},
	// The demuxer's worker is a module, as everything else here is.
	worker: { format: "es" },
	plugins: [
		tanstackRouter({
			target: "react",
			autoCodeSplitting: true,
		}),
		viteReact(),
		tailwindcss(),
		licences(),
	],
	envPrefix: ["C_", "VITE_"],
	resolve: {
		alias: {
			"@": fileURLToPath(new URL("./src", import.meta.url)),
		},
	},
}));
