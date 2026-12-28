//! Whether each metadata provider is set up and working, as the admin status and
//! the problems list both report it.

use crate::config::ServerConfig;
use crate::models::enrichment::{
    EnrichmentProviderState, MetadataProvider, MetadataProviderStatus,
};

/// Whether each metadata provider is configured, for the admin status
/// (FR-307): what the configuration asks for, against what the running
/// provider reports it can use (`available`). A provider in use is
/// configured; one the configuration asks for but the provider lacks could
/// not be built; one it does not ask for is not configured -- and a title
/// only it could match stays un-enriched.
pub(crate) fn provider_statuses(
    config: &ServerConfig,
    available: &[String],
) -> Vec<MetadataProviderStatus> {
    let set = |value: &Option<String>| value.as_deref().is_some_and(|value| !value.is_empty());
    [
        (
            MetadataProvider::Tmdb.as_str(),
            set(&config.tmdb_api_token),
            "set BEAM_TMDB_API_TOKEN to enrich titles from TMDB",
        ),
        (
            MetadataProvider::Anilist.as_str(),
            config.anilist_enabled,
            "set BEAM_ANILIST_ENABLED=true to enrich titles from AniList",
        ),
        (
            beam_index::providers::tvdb::PROVIDER,
            set(&config.tvdb_api_key),
            "set BEAM_TVDB_API_KEY to enrich titles from TheTVDB",
        ),
    ]
    .into_iter()
    .map(|(provider, requested, hint)| {
        let in_use = available.iter().any(|name| name == provider);
        let (state, detail) = match (in_use, requested) {
            (true, _) => (EnrichmentProviderState::Configured, None),
            (false, true) => (
                EnrichmentProviderState::Unavailable,
                Some(
                    "configured, but its client could not be built; the server log says why"
                        .to_owned(),
                ),
            ),
            (false, false) => (
                EnrichmentProviderState::NotConfigured,
                Some(hint.to_owned()),
            ),
        };
        MetadataProviderStatus {
            provider: provider.to_owned(),
            state,
            detail,
        }
    })
    .collect()
}
