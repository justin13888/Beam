//! Speaking to an identity provider that enforces FAPI 2.0 (ADR-0026).
//!
//! With a [`ClientKey`] in place of a client secret, every request Beam sends
//! the provider's token, device and pushed-request endpoints goes through
//! [`StrictClient`], which adds what the profile asks for:
//!
//! * `private_key_jwt` client authentication (RFC 7523);
//! * pushed authorization requests (RFC 9126);
//! * DPoP proofs, for tokens only their holder can use (RFC 9449).

use std::sync::{Arc, Mutex, PoisonError};

use beam_domain::services::{Clock, IdGenerator};
use openidconnect::AsyncHttpClient as _;
use openidconnect::core::{
    CoreClientAuthMethod, CoreJwsSigningAlgorithm, CoreTokenResponse, CoreTokenType,
};
use openidconnect::http::{Method, Request, header};
use openidconnect::url::{Url, form_urlencoded};
use openidconnect::{HttpRequest, HttpResponse, OAuth2TokenResponse as _};
use serde::Deserialize;
use serde_json::json;

use super::OidcError;
use super::discovered::{DiscoveryDocument, OidcHttpClient};

mod client_key;

use client_key::SIGNING_ALGORITHM;
pub use client_key::{ClientKey, InvalidClientKey};

/// How long a client assertion is good for: enough for one request, and for
/// clocks that disagree by a few seconds.
const ASSERTION_LIFETIME_SECS: i64 = 60;

/// RFC 7523 section 2.2's `client_assertion_type`.
const JWT_BEARER: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";

/// The response header a provider sends its DPoP nonce in.
const DPOP_NONCE: &str = "dpop-nonce";

/// One form field.
type Field<'a> = (&'a str, &'a str);

/// Beam as a FAPI 2.0 client of one provider.
#[derive(Debug)]
pub(super) struct StrictClient {
    issuer: String,
    client_id: String,
    push_url: String,
    authorize_url: Url,
    /// Proves who Beam is.
    key: ClientKey,
    /// Proves that a code or token is used by whoever it was issued to.
    dpop_key: ClientKey,
    http: OidcHttpClient,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    /// The last nonce the provider asked proofs to carry, if it ever did
    /// (RFC 9449 section 8).
    nonce: Mutex<Option<String>>,
}

impl StrictClient {
    /// A client of the provider `document` describes, or
    /// [`OidcError::Unsupported`] naming everything it says it cannot do.
    pub(super) fn new(
        document: &DiscoveryDocument,
        client_id: &str,
        key: ClientKey,
        http: OidcHttpClient,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
    ) -> Result<Self, OidcError> {
        let push_url = push_endpoint(document)?;
        Ok(Self {
            issuer: document.issuer().as_str().to_owned(),
            client_id: client_id.to_owned(),
            push_url,
            authorize_url: document.authorization_endpoint().url().clone(),
            dpop_key: key.dpop_key(),
            key,
            http,
            clock,
            ids,
            nonce: Mutex::new(None),
        })
    }

    /// Sends the sign-in request `auth_url` carries ahead of the browser, and
    /// returns the address to send the browser to instead, which names the
    /// request and says nothing about it.
    pub(super) async fn push(&self, auth_url: &Url) -> Result<String, OidcError> {
        #[derive(Deserialize)]
        struct Pushed {
            request_uri: String,
        }

        let query: Vec<_> = auth_url.query_pairs().collect();
        let mut form: Vec<Field> = query.iter().map(|(k, v)| (&**k, &**v)).collect();
        // Binds the code to the key as well (RFC 9449 section 10), so a stolen
        // one is of no use even to somebody holding the client key.
        let thumbprint = self.dpop_key.thumbprint();
        form.push(("dpop_jkt", &thumbprint));

        let response = self
            .send(&self.push_url, &form, None)
            .await
            .map_err(OidcError::Push)?;
        if !response.status().is_success() {
            return Err(OidcError::Push(refusal(&response)));
        }
        let pushed: Pushed = serde_json::from_slice(response.body())
            .map_err(|e| OidcError::Push(format!("unreadable response: {e}")))?;

        let mut browser_url = self.authorize_url.clone();
        browser_url
            .query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("request_uri", &pushed.request_uri);
        Ok(browser_url.into())
    }

    /// Asks the token endpoint for tokens bound to Beam's DPoP key.
    ///
    /// A provider that wants its nonce in the proof refuses the first request
    /// before it looks at the code, and says which nonce. The request is then
    /// sent once more; a second refusal stands.
    pub(super) async fn request_token(
        &self,
        token_url: &str,
        form: &[Field<'_>],
    ) -> Result<HttpResponse, OidcError> {
        let response = self
            .post(token_url, form, Some(self.proof(token_url)?))
            .await?;
        let nonce_given = self.remember_nonce(&response);
        if !(nonce_given && wants_nonce(&response)) {
            return Ok(response);
        }
        let response = self
            .post(token_url, form, Some(self.proof(token_url)?))
            .await?;
        self.remember_nonce(&response);
        Ok(response)
    }

    /// Posts `form`, signed as Beam, with a DPoP `proof` where one is needed.
    pub(super) async fn post(
        &self,
        url: &str,
        form: &[Field<'_>],
        proof: Option<String>,
    ) -> Result<HttpResponse, OidcError> {
        self.send(url, form, proof)
            .await
            .map_err(OidcError::Exchange)
    }

    /// [`Self::post`], leaving it to the caller to say which step of a
    /// sign-in failed when no answer comes back.
    async fn send(
        &self,
        url: &str,
        form: &[Field<'_>],
        proof: Option<String>,
    ) -> Result<HttpResponse, String> {
        let request = self.request(url, form, proof)?;
        self.http.call(request).await.map_err(|e| e.to_string())
    }

    fn request(
        &self,
        url: &str,
        form: &[Field<'_>],
        proof: Option<String>,
    ) -> Result<HttpRequest, String> {
        let body = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form.iter().filter(|(name, _)| *name != "client_id"))
            .append_pair("client_id", &self.client_id)
            .append_pair("client_assertion_type", JWT_BEARER)
            .append_pair("client_assertion", &self.assertion())
            .finish();
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(url)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(proof) = proof {
            request = request.header("DPoP", proof);
        }
        request.body(body.into_bytes()).map_err(|e| e.to_string())
    }

    /// Proof that a request is Beam's: good for a minute, at this provider
    /// only, once.
    fn assertion(&self) -> String {
        let now = self.clock.now().timestamp();
        self.key.sign(
            json!({ "typ": "JWT", "kid": self.key.thumbprint() }),
            &json!({
                "iss": self.client_id,
                "sub": self.client_id,
                "aud": self.issuer,
                "jti": self.ids.new_id(),
                "iat": now,
                "exp": now + ASSERTION_LIFETIME_SECS,
            }),
        )
    }

    /// Proof, for one `POST` to `url`, of holding the DPoP key.
    fn proof(&self, url: &str) -> Result<String, OidcError> {
        // `htu` leaves out the query and the fragment (RFC 9449 section 4.2).
        let mut htu = Url::parse(url).map_err(|e| OidcError::Exchange(e.to_string()))?;
        htu.set_query(None);
        htu.set_fragment(None);
        let mut claims = json!({
            "jti": self.ids.new_id(),
            "htm": "POST",
            "htu": htu,
            "iat": self.clock.now().timestamp(),
        });
        if let Some(nonce) = &*self.nonce.lock().unwrap_or_else(PoisonError::into_inner) {
            claims["nonce"] = nonce.as_str().into();
        }
        Ok(self.dpop_key.sign(
            json!({ "typ": "dpop+jwt", "jwk": self.dpop_key.bare_jwk() }),
            &claims,
        ))
    }

    /// Keeps the nonce `response` carries for the proofs after it, and says
    /// whether it carried one.
    fn remember_nonce(&self, response: &HttpResponse) -> bool {
        let given = response
            .headers()
            .get(DPOP_NONCE)
            .and_then(|value| value.to_str().ok());
        if let Some(given) = given {
            *self.nonce.lock().unwrap_or_else(PoisonError::into_inner) = Some(given.to_owned());
        }
        given.is_some()
    }
}

/// Where `document` takes pushed requests, once it is known to offer
/// everything else [`StrictClient`] and the callback need.
fn push_endpoint(document: &DiscoveryDocument) -> Result<String, OidcError> {
    let extra = document.additional_metadata();
    let signs_dpop = extra
        .dpop_signing_alg_values_supported
        .iter()
        .flatten()
        .any(|alg| alg == SIGNING_ALGORITHM);
    let authenticates = document
        .token_endpoint_auth_methods_supported()
        .is_some_and(|methods| methods.contains(&CoreClientAuthMethod::PrivateKeyJwt));
    let signs_assertions = document
        .token_endpoint_auth_signing_alg_values_supported()
        .is_some_and(|algs| algs.contains(&CoreJwsSigningAlgorithm::EdDsa));
    let names_issuer = extra.authorization_response_iss_parameter_supported == Some(true);

    let missing: Vec<&str> = [
        (
            authenticates,
            "private_key_jwt in token_endpoint_auth_methods_supported",
        ),
        (
            signs_assertions,
            "EdDSA in token_endpoint_auth_signing_alg_values_supported",
        ),
        (signs_dpop, "EdDSA in dpop_signing_alg_values_supported"),
        (
            names_issuer,
            "authorization_response_iss_parameter_supported",
        ),
        (
            extra.pushed_authorization_request_endpoint.is_some(),
            "pushed_authorization_request_endpoint",
        ),
    ]
    .into_iter()
    .filter_map(|(offered, what)| (!offered).then_some(what))
    .collect();

    match &extra.pushed_authorization_request_endpoint {
        Some(url) if missing.is_empty() => Ok(url.clone()),
        _ => Err(OidcError::Unsupported(missing.join(", "))),
    }
}

/// Refuses tokens that anyone who steals them could use, although Beam proved
/// a key to bind them to (RFC 9449 section 5).
pub(super) fn require_bound(token: &CoreTokenResponse) -> Result<(), OidcError> {
    match token.token_type() {
        CoreTokenType::Extension(name) if name.eq_ignore_ascii_case("DPoP") => Ok(()),
        _ => Err(OidcError::UnboundToken),
    }
}

/// An OAuth error body (RFC 6749 section 5.2).
#[derive(Deserialize)]
struct ErrorBody {
    error: String,
    error_description: Option<String>,
}

fn wants_nonce(response: &HttpResponse) -> bool {
    response.status().is_client_error()
        && serde_json::from_slice::<ErrorBody>(response.body())
            .is_ok_and(|body| body.error == "use_dpop_nonce")
}

/// What a refused request's response says about why.
pub(super) fn refusal(response: &HttpResponse) -> String {
    let status = response.status();
    match serde_json::from_slice::<ErrorBody>(response.body()) {
        Ok(ErrorBody {
            error,
            error_description: Some(description),
        }) => format!("refused with {status}: {error}: {description}"),
        Ok(ErrorBody { error, .. }) => format!("refused with {status}: {error}"),
        Err(_) => format!("refused with {status} and an unreadable body"),
    }
}

#[cfg(test)]
#[path = "fapi/strict_idp.rs"]
mod strict_idp;

#[cfg(test)]
#[path = "fapi/tests.rs"]
mod tests;
