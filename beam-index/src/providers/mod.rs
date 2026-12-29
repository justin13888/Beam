pub mod artwork;
pub mod cameo;
pub mod composite;
#[cfg(test)]
pub(crate) mod contract;
pub mod releases;
pub(crate) mod request_metrics;
#[cfg(test)]
pub(crate) mod stand_in;
pub mod telemetry;
pub mod tvdb;

pub use artwork::{ArtworkFetchLimits, ReqwestArtworkFetcher};
pub use cameo::{CameoEnrichmentProvider, CameoWiringConfig, build_client};
pub use composite::CompositeEnrichmentProvider;
pub use releases::GitHubReleaseSource;
pub use telemetry::ReqwestTelemetrySink;
pub use tvdb::{TvdbEnrichmentProvider, TvdbWiringConfig};
