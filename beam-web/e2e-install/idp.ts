export const IDP = "http://id.beam.localhost:1411";

/**
 * Ask Pocket ID's admin API for `path`: a POST of `body`, or a GET without one. By
 * loopback address, for a host whose resolver does not know `*.localhost`; a
 * browser does.
 */
// biome-ignore lint/suspicious/noExplicitAny: another program's JSON, read once.
export async function api(path: string, body?: object): Promise<any> {
	const response = await fetch(`http://127.0.0.1:1411/api/admin/${path}`, {
		method: body ? "POST" : "GET",
		headers: {
			"Content-Type": "application/json",
			"X-API-KEY": process.env.INSTALL_IDP_API_KEY ?? "",
		},
		body: body && JSON.stringify(body),
	});
	if (!response.ok)
		throw new Error(`${path}: ${response.status} ${await response.text()}`);
	return response.json();
}
