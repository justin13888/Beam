import { DemuxError } from "./demuxer";

/** Download and compile a WebAssembly module. */
export async function loadModule(url: string): Promise<WebAssembly.Module> {
	const response = await fetch(url).catch((error) => {
		throw new DemuxError("source", `a module did not load: ${error}`);
	});
	if (!response.ok) {
		throw new DemuxError("source", `a module answered ${response.status}`);
	}
	return WebAssembly.compile(await response.arrayBuffer());
}
