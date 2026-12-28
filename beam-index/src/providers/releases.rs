//! `reqwest`-backed [`ReleaseSource`] over GitHub's public release list (issue
//! #692). Asked only where the operator allowed it (`BEAM_RELEASE_CHECK_ENABLED`).

use std::time::Duration;

use beam_domain::providers::releases::{PublishedRelease, ReleaseSource, ReleaseSourceError};
use reqwest::{Client, Request};
use serde::Deserialize;

/// Where Beam is released. Not a setting: it is Beam's own release list or
/// none.
const RELEASES_URL: &str = "https://api.github.com/repos/justin13888/Beam/releases?per_page=30";

const TIMEOUT: Duration = Duration::from_secs(30);

/// GitHub refuses a request that names no client. No version: that would tell
/// it what this server runs.
const USER_AGENT: &str = "Beam";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
}

fn releases_request(client: &Client) -> reqwest::Result<Request> {
    client
        .get(RELEASES_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .build()
}

fn parse_releases(body: &[u8]) -> serde_json::Result<Vec<PublishedRelease>> {
    let releases: Vec<Release> = serde_json::from_slice(body)?;
    Ok(releases
        .into_iter()
        .filter(|release| !release.draft)
        .map(|release| PublishedRelease {
            tag: release.tag_name,
        })
        .collect())
}

/// See the module documentation.
#[derive(Debug)]
pub struct GitHubReleaseSource {
    client: Client,
}

impl GitHubReleaseSource {
    /// # Errors
    ///
    /// When no HTTP client can be built on this host.
    pub fn new() -> Result<Self, reqwest::Error> {
        let client = Client::builder().timeout(TIMEOUT).build()?;
        Ok(Self { client })
    }
}

#[async_trait::async_trait]
impl ReleaseSource for GitHubReleaseSource {
    async fn published(&self) -> Result<Vec<PublishedRelease>, ReleaseSourceError> {
        let failed = |error: reqwest::Error| ReleaseSourceError(error.to_string());
        let request = releases_request(&self.client).map_err(failed)?;
        let response = self.client.execute(request).await.map_err(failed)?;
        let response = response.error_for_status().map_err(failed)?;
        let body = response.bytes().await.map_err(failed)?;
        parse_releases(&body).map_err(|error| ReleaseSourceError(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GitHub learns that somebody asked, and nothing about this server.
    #[test]
    fn the_request_says_nothing_about_this_server() {
        let request = releases_request(&Client::new()).expect("request builds");

        assert_eq!(request.url().scheme(), "https");
        assert!(request.body().is_none());
        let headers: Vec<_> = request
            .headers()
            .iter()
            .map(|(name, value)| format!("{name}: {}", value.to_str().unwrap()))
            .collect();
        assert_eq!(headers.len(), 2, "{headers:?}");
        assert!(
            !headers.concat().contains(env!("CARGO_PKG_VERSION")),
            "{headers:?}"
        );
    }

    #[test]
    fn a_draft_is_not_published() {
        let body = br#"[
            {"tag_name":"v2.0.0","draft":true,"prerelease":false},
            {"tag_name":"v1.0.0","draft":false,"prerelease":false}
        ]"#;
        let tags: Vec<_> = parse_releases(body)
            .unwrap()
            .into_iter()
            .map(|release| release.tag)
            .collect();
        assert_eq!(tags, ["v1.0.0"]);
        assert!(parse_releases(b"<html>rate limited</html>").is_err());
    }
}
