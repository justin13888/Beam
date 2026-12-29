/**
 * Site-wide constants shared by the marketing pages and Starlight.
 *
 * These values have to appear in two places that cannot share a component: `Seo.astro` renders
 * the head for `src/pages/*`, while Starlight's pages are served by its own layout and take
 * extra tags through the `head` array in `astro.config.mjs`. Defining them here keeps the two
 * from drifting.
 */
export const site = {
	name: "Beam",
	/** Must match `site` in astro.config.mjs; used to absolutise URLs for crawlers. */
	origin: "https://beam.justinchung.net",
	description:
		"Your video, anywhere, securely. Beam is a self-hosted media server that plays your files in original quality, with sign-in through your own identity provider.",
	repo: "https://github.com/justin13888/beam",
	/** Named as the contact on the privacy policy and the Play listing. */
	maintainer: "Justin Chung",
	/**
	 * The privacy policy's route. Google Play's listing links here, so it must stay stable: Play
	 * Console stores the absolute URL and does not follow a moved page for you.
	 */
	privacyPath: "/privacy/",
	/**
	 * Lives in `public/` rather than `src/assets/` on purpose. Astro content-hashes assets it
	 * processes, and Starlight's `head` entries are static tag descriptors that cannot reference
	 * the hashed name. Crawlers also want an absolute URL here, not a path.
	 */
	ogImage: "/og/beam.png",
} as const;

export const ogImageUrl = new URL(site.ogImage, site.origin).href;
