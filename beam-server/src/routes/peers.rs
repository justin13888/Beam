//! `/v1/peer`: what the connected Stacks server calls (ADR-0030). This
//! server's public key, and the operations of the Stacks peer protocol, each
//! signed with the Stacks server's link key.
//!
//! A signature is a scheme of its own, [`PeerSignature`]: a session is not
//! read here, nor a signature anywhere else. It covers the body, which a guard
//! does not see, so a request is checked in two steps, and [`Signatures`]
//! carries what the first found to the second:
//!
//! 1. the guard [`SignedPeer`] checks the signatures over the head, so a
//!    stranger is refused before its body is read;
//! 2. the extractor [`Signed`] reads the body, up to [`MAX_BODY`], holds it to
//!    the signed digest and spends the nonce. Only then is the request the
//!    Stacks server's.
//!
//! An operation here takes both, and is mounted in [`signed_group`]. The types
//! of the bodies are `stacks_link::wire`'s.

use std::sync::{Arc, Mutex, PoisonError};

use kynos::error::rejection::{AuthRejection, BodyRejection};
use kynos::extract::FromRequest;
use kynos::extract::body::limit::{Capped, collect_capped, declared_length};
use kynos::extract::describe::{Describe, RequestContent};
use kynos::http::body::Body;
use kynos::http::{HeaderMap, Method, Parts, Request, Response, StatusCode, Uri};
use kynos::middleware::catch_panic::Propagate;
use kynos::middleware::stack::Cons;
use kynos::middleware::{Continued, Interceptor, Next};
use kynos::prelude::*;
use kynos::response::status::NoContent;
use kynos::response::{IntoResponse, Responses};
use kynos::router::operation::OperationCx;
use kynos::schema::registry::Registry;
use kynos::security::auth::Auth;
use kynos::security::carrier::Carries;
use kynos::security::{Authenticates, Authenticator, SecurityScheme as _};
use stacks_link::wire::{
    EndLink, LinkEventBatch, LookUpPairing, PairingRequest, RedeemPairing, RedeemedPairing,
};
use stacks_link::{PendingRequest, PublicKeyDocument, RequestHead};

use crate::routes::api_error::{ERROR_BASE, INTERNAL_DETAIL, InternalError, ServerFault};
use crate::routes::rate_limit::{BeamLimiter, BeamRateLimit, Class};
use crate::routes::tags::Peer;
use crate::routes::{SameOriginOnWrites, v1_group};
use crate::services::stacks_link::accounts::{LinkUnusable, PairingError, StacksAccounts};
use crate::services::stacks_link::{CHECK_COOLDOWN, Refusal, StacksLink};
use crate::state::AppState;

/// The largest body a peer operation reads: the protocol's largest, a batch of
/// 100 events, needs well under half of it.
pub(crate) const MAX_BODY: u64 = 256 * 1024;

/// The problem `detail` where no Stacks server is connected.
pub(super) const NOT_CONNECTED: &str = "no Stacks server is connected to this server";

// ------------------------------------------------------------------ the scheme

/// The headers a signature travels with (RFC 9421 and RFC 9530).
#[derive(Debug, HeaderParams)]
pub struct SignatureHeaders {
    /// What the `ed25519` and `ml-dsa-65` signatures cover, and their
    /// parameters.
    #[header(rename = "Signature-Input")]
    pub signature_input: String,
    /// The SHA-256 of the body: `sha-256=:…:`.
    #[header(rename = "Content-Digest")]
    pub content_digest: String,
    /// The key fingerprint of the server the request is for.
    #[header(rename = "Stacks-Link-Receiver")]
    pub stacks_link_receiver: String,
}

/// A request signed by the connected Stacks server.
#[derive(SecurityScheme)]
#[security(api_key(in = "header", name = "Signature"))]
#[security(name = "PeerSignature", credential = HeadVerified, challenge = "Signature")]
#[security(unavailable, forbids = false, reads = SignatureHeaders, carrier = manual)]
#[security(
    description = "The Stacks server's hybrid Ed25519 and ML-DSA-65 signatures over the request \
                   (HTTP Message Signatures, RFC 9421), as the Stacks peer protocol specifies \
                   (ADR-0030). Only the server the administrator connected is accepted. Not for \
                   clients: they present a session."
)]
pub struct PeerSignature;

/// The Stacks server calls, and everything about its request but the body
/// holds.
pub type SignedPeer = Auth<PeerSignature>;

/// That the head was verified. It names nobody on purpose: a request is
/// somebody's only once [`Signed`] has read its body.
pub struct HeadVerified(());

/// The head of a request, for the signature over it.
pub struct SignedHead {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    exchange: Exchange,
}

impl Carries for PeerSignature {
    type Presented = SignedHead;

    fn present(parts: &Parts) -> Result<Option<SignedHead>, AuthRejection> {
        // An operation mounted without `Signatures` has nowhere to keep what
        // the body is checked against, and takes no request.
        let exchange = parts
            .extensions
            .get::<Exchange>()
            .cloned()
            .ok_or_else(AuthRejection::unauthenticated)?;
        Ok(Some(SignedHead {
            method: parts.method.clone(),
            uri: parts.uri.clone(),
            headers: parts.headers.clone(),
            exchange,
        }))
    }
}

/// Verifies a [`PeerSignature`].
pub struct PeerAuthenticator;

impl Authenticator<PeerSignature, AppState> for PeerAuthenticator {
    async fn authenticate(
        &self,
        presented: SignedHead,
        state: &AppState,
    ) -> Result<HeadVerified, AuthRejection> {
        let SignedHead {
            method,
            uri,
            headers,
            exchange,
        } = presented;
        let Some(link) = &state.services.stacks_link else {
            exchange.refused(NOT_CONNECTED.to_owned());
            return Err(AuthRejection::unauthenticated());
        };
        let head = RequestHead {
            method: &method,
            uri: &uri,
        };
        let pending = link
            .verify_head(head, &headers)
            .await
            .map_err(|refusal| refuse(&refusal, &exchange))?;
        exchange.verified(pending);
        Ok(HeadVerified(()))
    }
}

impl Authenticates<PeerSignature> for AppState {
    type Authenticator = PeerAuthenticator;

    fn authenticator(&self) -> &PeerAuthenticator {
        &PeerAuthenticator
    }
}

/// The response to a refused request: a 503 when it may be fine and could not
/// be checked, or else a 401, for which the reason is left in `exchange`.
fn refuse(refusal: &Refusal, exchange: &Exchange) -> AuthRejection {
    if refusal.is_temporary() {
        AuthRejection::unavailable::<PeerSignature>().with_retry_after(CHECK_COOLDOWN)
    } else {
        exchange.refused(refusal.to_string());
        AuthRejection::unauthenticated()
    }
}

// ------------------------------------------------------------ signed requests

/// What the guard and the body extractor of one request tell each other, and
/// [`Signatures`].
#[derive(Clone, Default)]
struct Exchange(Arc<Mutex<ExchangeState>>);

#[derive(Default)]
struct ExchangeState {
    pending: Option<PendingRequest>,
    refusal: Option<String>,
}

impl Exchange {
    fn with<T>(&self, f: impl FnOnce(&mut ExchangeState) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Keep a request whose head passed, for its body to be checked.
    fn verified(&self, pending: PendingRequest) {
        self.with(|state| state.pending = Some(pending));
    }

    /// Keep why the request was refused, for the response to say.
    fn refused(&self, why: String) {
        self.with(|state| state.refusal = Some(why));
    }
}

/// The request was not accepted as the Stacks server's.
///
/// The type is the protocol's and not one of Beam's: it is what the Stacks
/// server acts on.
#[derive(Debug, thiserror::Error, ApiError)]
#[error("{reason}")]
#[problem(
    type = "https://github.com/justin13888/Stacks/blob/master/docs/peer-protocol.md#signature-refused",
    status = 401,
    title = "Signature refused"
)]
pub struct SignatureRefused {
    reason: String,
    #[problem(headers)]
    challenge: Challenge,
}

/// The challenge every 401 carries.
#[derive(Debug, HeaderParams)]
pub struct Challenge {
    /// How a request proves who sent it.
    #[header(rename = "WWW-Authenticate")]
    pub www_authenticate: String,
}

/// Opens an [`Exchange`] for each request, and answers one that was refused
/// with the protocol's own problem type, which a guard cannot name.
pub struct Signatures;

impl Interceptor<AppState> for Signatures {
    type Reads = ();
    type Adds = ();
    type Short = SignatureRefused;

    async fn intercept(
        &self,
        mut request: Request,
        (): (),
        _state: &AppState,
        next: Next<'_, AppState>,
    ) -> Result<Continued<()>, SignatureRefused> {
        let exchange = Exchange::default();
        request.extensions_mut().insert(exchange.clone());
        let answered = next.run(request).await;
        if answered.status() != StatusCode::UNAUTHORIZED {
            return Ok(answered);
        }
        Err(SignatureRefused {
            reason: exchange
                .with(|state| state.refusal.take())
                .unwrap_or_else(|| "the request is not signed".to_owned()),
            challenge: Challenge {
                www_authenticate: PeerSignature::challenge().unwrap_or_default().to_owned(),
            },
        })
    }
}

/// The body of a request of the Stacks server: whole, unaltered and received
/// for the first time.
pub struct Signed<B>(pub B);

/// Why a signed body was not accepted. The 401 and the 503 are the guard's,
/// which declares them.
pub enum SignedRejection {
    Signature(AuthRejection),
    Body(BodyRejection),
}

impl IntoResponse for SignedRejection {
    fn into_response(self) -> Response {
        match self {
            Self::Signature(rejection) => rejection
                .with_challenge(PeerSignature::challenge())
                .into_response(),
            Self::Body(rejection) => rejection.into_response(),
        }
    }
}

impl Responses for SignedRejection {
    fn responses(registry: &mut Registry) -> kynos::openapi::Responses {
        BodyRejection::responses(registry)
    }
}

impl<B: RequestContent> Describe for Signed<B> {
    fn describe(operation: &mut OperationCx<'_>) {
        B::describe(operation);
    }
}

impl<B: FromRequest<AppState, Rejection = BodyRejection>> FromRequest<AppState> for Signed<B> {
    type Rejection = SignedRejection;

    async fn from_request(
        parts: &mut Parts,
        body: Body,
        state: &AppState,
    ) -> Result<Self, SignedRejection> {
        let unauthenticated = || SignedRejection::Signature(AuthRejection::unauthenticated());
        // What the guard verified. Without the guard there is none, and
        // nothing says whose request it is.
        let exchange = parts
            .extensions
            .get::<Exchange>()
            .cloned()
            .ok_or_else(unauthenticated)?;
        let pending = exchange
            .with(|state| state.pending.take())
            .ok_or_else(unauthenticated)?;
        let link = state
            .services
            .stacks_link
            .as_ref()
            .ok_or_else(unauthenticated)?;

        let too_large = || SignedRejection::Body(BodyRejection::TooLarge { limit: MAX_BODY });
        if declared_length(&parts.headers).is_some_and(|length| length > MAX_BODY) {
            return Err(too_large());
        }
        let bytes = match collect_capped(body, MAX_BODY).await {
            Capped::Whole(bytes) => bytes,
            cut_short => {
                // The body's own extractor says how the transfer failed.
                let body = cut_short.into_body().ok_or_else(too_large)?;
                return match B::from_request(parts, body, state).await {
                    Err(rejection) => Err(SignedRejection::Body(rejection)),
                    Ok(_) => Err(unauthenticated()),
                };
            }
        };
        link.accept(pending, &bytes)
            .await
            .map_err(|refusal| SignedRejection::Signature(refuse(&refusal, &exchange)))?;
        B::from_request(parts, Body::from_bytes(bytes), state)
            .await
            .map(Self)
            .map_err(SignedRejection::Body)
    }
}

// ----------------------------------------------------------------- operations

/// Why there is no key to read.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LinkKeyError {
    /// No Stacks server is connected, so this server has no link key.
    #[error("{}", NOT_CONNECTED)]
    #[problem(status = 404, title = "Link not configured")]
    LinkNotConfigured,
}

/// This server's public link key, for the Stacks server to check its requests
/// with.
///
/// Anybody may read it. It proves nothing until its fingerprint is the one an
/// administrator was given.
#[kynos::get("/peer/key", tag = Peer, operation_id = "getLinkKey")]
pub async fn get_link_key(
    Inject(state): Inject<AppState>,
) -> Result<Json<PublicKeyDocument>, LinkKeyError> {
    let link = state
        .services
        .stacks_link
        .as_ref()
        .ok_or(LinkKeyError::LinkNotConfigured)?;
    Ok(Json(link.public_key().document()))
}

/// Why a pairing code was not accepted. The 404 is the protocol's type and not
/// one of Beam's, like [`SignatureRefused`].
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum PeerPairingError {
    /// Unknown, expired or used, or the link id is taken. It does not say
    /// which.
    #[error("the pairing code is unknown, expired or used")]
    #[problem(
        type = "https://github.com/justin13888/Stacks/blob/master/docs/peer-protocol.md#pairing-refused",
        status = 404,
        title = "Pairing refused"
    )]
    PairingRefused,

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

impl From<PairingError> for PeerPairingError {
    fn from(error: PairingError) -> Self {
        match error {
            PairingError::Refused => Self::PairingRefused,
            PairingError::Db(error) => Self::Internal(ServerFault::new(error)),
        }
    }
}

/// Why an operation on a link is not carried out, for every operation that
/// names one but `links/end`: what [`StacksAccounts::usable`] answers, as the
/// problems the Stacks server acts on.
#[derive(Debug, thiserror::Error, ApiError)]
#[problem(base = ERROR_BASE)]
pub enum LinkRefused {
    /// The Stacks server ends its side.
    #[error("the link was ended or does not exist")]
    #[problem(
        type = "https://github.com/justin13888/Stacks/blob/master/docs/peer-protocol.md#link-ended",
        status = 410,
        title = "Link ended"
    )]
    Ended,

    /// The Stacks server keeps what it has to send, and tries again later.
    #[error("the account of the link is disabled")]
    #[problem(
        type = "https://github.com/justin13888/Stacks/blob/master/docs/peer-protocol.md#link-suspended",
        status = 403,
        title = "Link suspended"
    )]
    Suspended,

    /// The Stacks server keeps what it has to send, and tries again soon.
    #[error("the link is not confirmed yet")]
    #[problem(
        type = "https://github.com/justin13888/Stacks/blob/master/docs/peer-protocol.md#link-pending",
        status = 409,
        title = "Link pending"
    )]
    Pending,

    #[error("{}", INTERNAL_DETAIL)]
    #[problem(status = 500, title = "Internal server error")]
    Internal(#[source] ServerFault),
}

impl From<LinkUnusable> for LinkRefused {
    fn from(unusable: LinkUnusable) -> Self {
        match unusable {
            LinkUnusable::Ended => Self::Ended,
            LinkUnusable::Suspended => Self::Suspended,
            LinkUnusable::Pending => Self::Pending,
            LinkUnusable::Db(error) => Self::Internal(ServerFault::new(error)),
        }
    }
}

/// The link to the Stacks server. A request that passed [`SignedPeer`] came
/// from it, so there always is one.
fn stacks(state: &AppState) -> Result<&Arc<StacksLink>, ServerFault> {
    let link = state.services.stacks_link.as_ref();
    link.ok_or_else(|| ServerFault::new(NOT_CONNECTED))
}

fn accounts(state: &AppState) -> Result<&Arc<StacksAccounts>, ServerFault> {
    stacks(state).map(|link| link.accounts())
}

/// Say whose pairing code this is, for the user to check on Stacks. Does not
/// spend it.
#[kynos::post("/peer/pairings/lookup", tag = Peer, operation_id = "lookUpPeerPairing")]
pub async fn look_up_pairing(
    Auth(_head): SignedPeer,
    Inject(state): Inject<AppState>,
    Signed(Json(asked)): Signed<Json<LookUpPairing>>,
) -> Result<Json<PairingRequest>, PeerPairingError> {
    let accounts = accounts(&state).map_err(PeerPairingError::Internal)?;
    Ok(Json(accounts.look_up(&asked.code).await?))
}

/// Spend a pairing code, because its user approved it on Stacks.
///
/// The link is pending until the browser session that began brings the
/// confirmation back. Repeating this for the same link answers the same.
#[kynos::post("/peer/pairings/redeem", tag = Peer, operation_id = "redeemPeerPairing")]
pub async fn redeem_pairing(
    Auth(_head): SignedPeer,
    Inject(state): Inject<AppState>,
    Signed(Json(approved)): Signed<Json<RedeemPairing>>,
) -> Result<Json<RedeemedPairing>, PeerPairingError> {
    let RedeemPairing {
        code,
        link,
        account,
    } = approved;
    let accounts = accounts(&state).map_err(PeerPairingError::Internal)?;
    let account = accounts.redeem(&code, link, account).await?;
    Ok(Json(RedeemedPairing { account }))
}

/// End a link between two accounts, because the Stacks server ended its side.
///
/// Succeeds for a link that has already ended or never existed, and ends one
/// that is still pending.
#[kynos::post("/peer/links/end", tag = Peer, operation_id = "endPeerLink")]
pub async fn end_peer_link(
    Auth(_head): SignedPeer,
    Inject(state): Inject<AppState>,
    Signed(Json(ended)): Signed<Json<EndLink>>,
) -> Result<NoContent, InternalError> {
    accounts(&state)
        .map_err(InternalError::Internal)?
        .ended_by_stacks(ended.link)
        .await
        .map_err(|error| InternalError::Internal(ServerFault::new(error)))?;
    Ok(NoContent)
}

/// Take in what a linked user watched and unwatched on the Stacks server, and
/// where they stopped, oldest first.
///
/// Succeeds once every event is dealt with: applied, seen before, or dropped
/// because this server does not have the title. It does not say which, so it
/// tells nothing of what is in the library. An event of a kind this version
/// does not know is dropped too, and so is a position in a cut of the title
/// this server does not have.
#[kynos::post("/peer/events", tag = Peer, operation_id = "receivePeerEvents")]
pub async fn receive_events(
    Auth(_head): SignedPeer,
    Inject(state): Inject<AppState>,
    Signed(Json(batch)): Signed<Json<LinkEventBatch>>,
) -> Result<NoContent, LinkRefused> {
    let LinkEventBatch { link, events } = batch;
    let stacks = stacks(&state).map_err(LinkRefused::Internal)?;
    stacks.sync().receive(link, events).await?;
    Ok(NoContent)
}

/// A `v1_group` with a [`Class::Peer`] limit, as [`key_group`] returns it.
type KeyScopes = Cons<BeamLimiter, Cons<SameOriginOnWrites, ()>>;

/// The interceptors of [`signed_group`]. The limiter is outermost, so a
/// stranger spends its budget before it costs a signature check.
type SignedScopes = Cons<BeamLimiter, Cons<Signatures, Cons<SameOriginOnWrites, ()>>>;

/// The public key, which is asked for unsigned.
pub(crate) fn key_group() -> Group<AppState, Propagate, KeyScopes> {
    v1_group()
        .mount(kynos::routes![get_link_key])
        .intercept(BeamRateLimit::interceptor(Class::Peer))
}

/// The signed operations.
pub(crate) fn signed_group() -> Group<AppState, Propagate, SignedScopes> {
    v1_group()
        .mount(kynos::routes![
            look_up_pairing,
            redeem_pairing,
            end_peer_link,
            receive_events
        ])
        .intercept(Signatures)
        .intercept(BeamRateLimit::interceptor(Class::Peer))
}

#[cfg(test)]
#[path = "peers_tests.rs"]
mod tests;
