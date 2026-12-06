import { waitFor } from "@testing-library/react";
import { HttpResponse, http } from "msw";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { server } from "@/test/server";

// Unlike `media.$id.test.tsx`, this file mounts the real `VideoPlayer`, so it
// asserts what the page puts on the media element itself rather than what it
// hands a stand-in.

beforeEach(() => {
	// jsdom's `canPlayType` answers "" for every type, so without this the page
	// finds nothing playable and mounts no player.
	vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue(
		"probably",
	);
});

afterEach(() => {
	vi.restoreAllMocks();
});

describe("/media/$id (player element)", () => {
	it("puts the video element in credentialed CORS mode, so the session cookie goes with the subtitle files", async () => {
		const movie = factory.movie({ id: "movie-1", file_id: "file-hd" });
		server.use(
			http.get(`${BASE_URL}/v1/media/:id`, () =>
				HttpResponse.json({ media_type: "movie", ...movie }),
			),
			http.get(`${BASE_URL}/v1/media/:id/sources`, () =>
				HttpResponse.json<components["schemas"]["MediaSourceConnection"]>(
					factory.connection([
						factory.mediaSource({
							file_id: "file-hd",
							video_tracks: [
								{
									index: 0,
									codec: "h264",
									width: 1920,
									height: 1080,
									frame_rate: 24,
									bit_rate: 5_000_000,
									hdr_format: null,
								},
							],
						}),
					]),
				),
			),
		);
		const { container } = renderRoute("/media/movie-1");

		await waitFor(() => {
			const video = container.querySelector("video");
			expect(video).not.toBeNull();
			expect(video).toHaveAttribute("crossorigin", "use-credentials");
		});
	});
});
