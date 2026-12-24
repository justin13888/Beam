//! Generates the Beam REST client from the vendored OpenAPI document.
//!
//! The client is never hand-written: `api/openapi.json` is exported from
//! `beam-server`'s own handler annotations (`mise run codegen:openapi`), and
//! spargen lowers it to Rust at compile time. A server-side contract change
//! that this crate has not absorbed therefore fails the build rather than
//! drifting silently -- the Rust twin of the TypeScript client's
//! compiler-as-contract-check.

use spargen::{OmitMethod, OmitRule};

/// The media-delivery operations, which this client does not call.
///
/// Playback never goes through the generated client. `MediaSource` carries
/// `stream_url` and `download_url`, `ServerRecord::absolute_url` resolves them
/// against the origin, and the absolute URL is handed to Media3, which does its
/// own HTTP so it can range-request and seek (see `servers.rs` and
/// `playback_config` in `ffi/playback.rs`). Generating a Rust method that
/// buffers a 40 GiB response into memory would be generating something no
/// caller may use.
///
/// So these are omitted because they are genuinely not part of this client's
/// surface. They once also raised a spargen diagnostic -- E009 rejected the
/// `"schema": {}` Kynos writes for a binary body, getkono/spargen#72 -- which
/// spargen 0.5 fixes. The rules stay: the paragraph above is reason enough on
/// its own, and dropping them would generate the four methods this client is
/// deliberately without.
const MEDIA_DELIVERY: [(OmitMethod, &str); 4] = [
    (OmitMethod::Get, "/v1/files/{file_id}/stream"),
    (OmitMethod::Head, "/v1/files/{file_id}/stream"),
    (OmitMethod::Get, "/v1/files/{file_id}/download"),
    (OmitMethod::Head, "/v1/files/{file_id}/download"),
];

/// The artwork operations, which this client does not call either.
///
/// Poster and backdrop art is fetched by the platform's image loader -- Coil
/// on Android, `URLSession` on Apple -- because those cache to disk, decode
/// incrementally and size to the view. This crate's part is already done by
/// `ServerRecord::absolute_url`, which turns the relative artwork path the
/// catalog carries into the absolute URL the loader is handed (see
/// `catalog/`). A generated method returning a `Vec<u8>` of a poster would
/// be a method with no caller, for the same reason as the four above.
///
/// These too once raised E009, because spargen could not classify a media type
/// range such as `image/*` (getkono/spargen#82, fixed in spargen 0.5). The
/// rules stay for the reason in the paragraph above.
const ARTWORK: [(OmitMethod, &str); 2] = [
    (OmitMethod::Get, "/v1/artwork/{kind}/{id}/{variant}"),
    (OmitMethod::Head, "/v1/artwork/{kind}/{id}/{variant}"),
];

/// The subtitle operations (issue #189), which this client does not call
/// either.
///
/// A subtitle track carries its `url` and `webvtt_url` the way a source
/// carries `stream_url`: `ServerRecord::absolute_url` resolves them against the
/// origin, and the player fetches them itself -- Media3 as a subtitle
/// configuration, `AVPlayer` as a text track -- so a generated method
/// returning the file's bytes would have no caller.
const SUBTITLE_DELIVERY: [(OmitMethod, &str); 2] = [
    (
        OmitMethod::Get,
        "/v1/files/{file_id}/subtitles/{subtitle_id}",
    ),
    (
        OmitMethod::Get,
        "/v1/files/{file_id}/subtitles/{subtitle_id}/webvtt",
    ),
];

/// The trickplay operations (issue #265), which this client does not call
/// either: a source's `trickplay.sheet_urls` are resolved against the origin
/// by `ServerRecord::absolute_url` like every other delivery URL, and the
/// platform's image loader fetches and caches the sheets.
const TRICKPLAY_DELIVERY: [(OmitMethod, &str); 2] = [
    (OmitMethod::Get, "/v1/files/{file_id}/trickplay/{sheet}"),
    (OmitMethod::Head, "/v1/files/{file_id}/trickplay/{sheet}"),
];

fn main() {
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR is set by cargo");

    // An installed app outlives the server release it was built against, so a
    // value a later server adds must decode rather than fail the response
    // holding it (ADR-0021). String enums are open by default; both settings
    // are named so that a change to spargen's defaults cannot close them.
    let mut spec = spargen::Spec::new("api/openapi.json")
        .with_carve(spargen::Carve::Off)
        .with_closed_enums(spargen::StringEnums::Open)
        .with_open_unions(spargen::UnionTags::Open);
    for (method, path) in MEDIA_DELIVERY
        .into_iter()
        .chain(ARTWORK)
        .chain(SUBTITLE_DELIVERY)
        .chain(TRICKPLAY_DELIVERY)
    {
        spec = spec.add_omit_rule(OmitRule::operation(method, path));
    }

    let build = spec.build(format!("{out_dir}/beam_api.rs"));

    let report = spargen::generate(&build);
    for diagnostic in report.diagnostics() {
        println!("cargo::warning={diagnostic}");
    }
    assert!(
        matches!(
            report.outcome(),
            spargen::Outcome::Generated | spargen::Outcome::Cached
        ),
        "spargen could not generate the Beam client: {report}"
    );
}
