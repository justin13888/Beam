//! A loopback identity provider that enforces FAPI 2.0, for [`super::tests`].
//!
//! It refuses what symbolon refuses of an app with `keys` and no `legacy_`
//! setting, and checks every signature with code of its own rather than
//! [`super::ClientKey`]'s, so the two cannot be wrong in the same way.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use openidconnect::url::form_urlencoded;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;

use crate::utils::oidc::discovered::http_client_tests::read_request;

pub(super) const CLIENT_ID: &str = "beam";
pub(super) const REDIRECT_URL: &str = "https://beam.example.com/v1/auth/callback";

/// RFC 8037 appendix A's key, which Beam signs with, and the public half
/// registered here.
pub(super) const CLIENT_KEY: &str =
    "MC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g";
const REGISTERED_KEY: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";

/// One request it received.
#[derive(Clone, Debug)]
pub(super) struct Received {
    pub(super) path: String,
    headers: Vec<(String, String)>,
    query: HashMap<String, String>,
    pub(super) form: HashMap<String, String>,
}

impl Received {
    fn parse(raw: &str) -> Self {
        let pairs = |text: &str| -> HashMap<String, String> {
            let all: Vec<_> = form_urlencoded::parse(text.as_bytes())
                .into_owned()
                .collect();
            let map: HashMap<_, _> = all.iter().cloned().collect();
            assert_eq!(map.len(), all.len(), "a parameter is there twice: {text}");
            map
        };
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let mut lines = head.lines();
        let target = lines.next().unwrap().split(' ').nth(1).unwrap();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Self {
            path: path.to_owned(),
            headers: lines
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
                .collect(),
            query: pairs(query),
            form: pairs(body),
        }
    }

    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn field(&self, name: &str) -> &str {
        self.form.get(name).map_or("", String::as_str)
    }

    /// The claims of the client assertion, unverified.
    pub(super) fn assertion_claims(&self) -> Value {
        decode(self.field("client_assertion").split('.').nth(1).unwrap()).unwrap()
    }
}

/// An error response: status, OAuth error code, and why.
type Refused = (u16, &'static str, String);

fn refused<T>(error: &'static str, why: impl Into<String>) -> Result<T, Refused> {
    Err((400, error, why.into()))
}

#[derive(Default)]
struct State {
    issuer: String,
    /// Hang up on every request instead of answering.
    down: bool,
    /// Laid over the discovery document; `null` removes a member.
    changes: Value,
    /// What proofs must carry, if anything. Only the token endpoint says so.
    nonce: Option<Nonce>,
    /// The `token_type` it answers with.
    token_type: String,
    used: HashSet<String>,
    pushed: HashMap<String, HashMap<String, String>>,
    codes: HashMap<String, HashMap<String, String>>,
    issued: u64,
    received: Vec<Received>,
}

struct Nonce {
    generation: u64,
    /// `true` never accepts a nonce: each proof is told of a newer one.
    insatiable: bool,
}

pub(super) struct StrictIdp {
    pub(super) issuer: String,
    state: Arc<Mutex<State>>,
}

impl StrictIdp {
    pub(super) async fn start() -> Self {
        Self::start_with(json!({})).await
    }

    /// One whose discovery document has `changes` laid over it.
    pub(super) async fn start_with(changes: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State {
            issuer: issuer.clone(),
            changes,
            token_type: "DPoP".to_owned(),
            ..State::default()
        }));
        let server = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let request = Received::parse(&read_request(&mut stream).await);
                if server.lock().unwrap().down {
                    continue;
                }
                let response = server.lock().unwrap().respond(request);
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        Self { issuer, state }
    }

    /// Stop answering, or answer again.
    pub(super) fn set_down(&self, down: bool) {
        self.state.lock().unwrap().down = down;
    }

    /// Demand a nonce in every proof from now on, other than any before it.
    pub(super) fn demand_new_nonce(&self) {
        let mut state = self.state.lock().unwrap();
        let generation = state.nonce.as_ref().map_or(1, |nonce| nonce.generation + 1);
        state.nonce = Some(Nonce {
            generation,
            insatiable: false,
        });
    }

    /// Demand a nonce, and be satisfied with none.
    pub(super) fn demand_endless_nonces(&self) {
        self.demand_new_nonce();
        self.state
            .lock()
            .unwrap()
            .nonce
            .as_mut()
            .unwrap()
            .insatiable = true;
    }

    /// Answer the token endpoint with this `token_type`.
    pub(super) fn answer_with_token_type(&self, token_type: &str) {
        self.state.lock().unwrap().token_type = token_type.to_owned();
    }

    /// Every request to `path`, in order.
    pub(super) fn received(&self, path: &str) -> Vec<Received> {
        let state = self.state.lock().unwrap();
        state
            .received
            .iter()
            .filter(|request| request.path == path)
            .cloned()
            .collect()
    }

    /// The browser at `url`: the code it comes back with, or why there is
    /// none. The user approving is implied.
    pub(super) async fn visit(&self, url: &str) -> Result<String, String> {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client.get(url).send().await.unwrap();
        let ok = response.status().is_success();
        let body: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        if ok {
            Ok(body["code"].as_str().unwrap().to_owned())
        } else {
            Err(body["error_description"].as_str().unwrap().to_owned())
        }
    }
}

impl State {
    fn respond(&mut self, request: Received) -> String {
        let answer = match request.path.as_str() {
            "/.well-known/openid-configuration" => Ok(self.discovery()),
            "/keys" => Ok(json!({ "keys": [signing_jwk()] })),
            "/par" => self.push(&request),
            "/auth" => self.authorize(&request),
            "/device" => self.device(&request),
            "/token" => self.token(&request),
            path => refused("invalid_request", format!("nothing at {path}")),
        };
        let nonce = match &self.nonce {
            Some(nonce) if request.path == "/token" => format!("DPoP-Nonce: {}\r\n", nonce.text()),
            _ => String::new(),
        };
        self.received.push(request);
        let (status, body) = match answer {
            Ok(body) => (200, body),
            Err((status, error, why)) => {
                (status, json!({ "error": error, "error_description": why }))
            }
        };
        let body = body.to_string();
        format!(
            "HTTP/1.1 {status} Whatever\r\nContent-Type: application/json\r\n{nonce}\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn discovery(&self) -> Value {
        let at = |path: &str| format!("{}{path}", self.issuer);
        let mut document = json!({
            "issuer": self.issuer,
            "authorization_endpoint": at("/auth"),
            "token_endpoint": at("/token"),
            "jwks_uri": at("/keys"),
            "pushed_authorization_request_endpoint": at("/par"),
            "require_pushed_authorization_requests": true,
            "device_authorization_endpoint": at("/device"),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["EdDSA"],
            "token_endpoint_auth_methods_supported": ["private_key_jwt"],
            "token_endpoint_auth_signing_alg_values_supported": ["EdDSA"],
            "dpop_signing_alg_values_supported": ["EdDSA"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": true,
        });
        for (name, value) in self.changes.as_object().unwrap() {
            if value.is_null() {
                document.as_object_mut().unwrap().remove(name);
            } else {
                document[name] = value.clone();
            }
        }
        document
    }

    /// Whether the request is Beam's, proved with its key and no other way.
    fn authenticate(&mut self, request: &Received) -> Result<(), Refused> {
        if request.header("authorization").is_some() || request.form.contains_key("client_secret") {
            return refused("invalid_client", "a client secret is not accepted");
        }
        if request.field("client_assertion_type")
            != "urn:ietf:params:oauth:client-assertion-type:jwt-bearer"
        {
            return refused("invalid_client", "no client assertion");
        }
        let Some((header, claims)) = verified(request.field("client_assertion"), |_| {
            Some(REGISTERED_KEY.to_owned())
        }) else {
            return refused("invalid_client", "assertion not signed with the key");
        };
        let now = chrono::Utc::now().timestamp();
        let expires = claims["exp"].as_i64().unwrap_or(0);
        if header["alg"] != "EdDSA" {
            return refused("invalid_client", "wrong alg");
        }
        if claims["iss"] != CLIENT_ID
            || claims["sub"] != CLIENT_ID
            || request.field("client_id") != CLIENT_ID
        {
            return refused(
                "invalid_client",
                "iss, sub and client_id must be the client",
            );
        }
        // As one string: a list would name others too.
        if claims["aud"] != self.issuer.as_str() {
            return refused("invalid_client", "aud must be the issuer alone");
        }
        if !(now..=now + 300).contains(&expires) {
            return refused("invalid_client", "exp is past, or too far away");
        }
        self.use_once("assertion", &claims)
            .or_else(|why| refused("invalid_client", why))
    }

    /// The thumbprint of the key the request's DPoP proof is signed with.
    fn proven_key(&mut self, request: &Received) -> Result<String, Refused> {
        let bad = |why: &str| refused("invalid_dpop_proof", why);
        let Some(proof) = request.header("dpop") else {
            return bad("no proof");
        };
        let of = |header: &Value| header["jwk"]["x"].as_str().map(str::to_owned);
        let Some((header, claims)) = verified(proof, of) else {
            return bad("not signed with the key in it");
        };
        let now = chrono::Utc::now().timestamp();
        let jwk = &header["jwk"];
        if header["typ"] != "dpop+jwt" || header["alg"] != "EdDSA" || !jwk["d"].is_null() {
            return bad("wrong header");
        }
        if claims["htm"] != "POST" || claims["htu"] != format!("{}{}", self.issuer, request.path) {
            return bad("made for another request");
        }
        if (now - claims["iat"].as_i64().unwrap_or(0)).abs() > 60 {
            return bad("too old");
        }
        if let Some(nonce) = &mut self.nonce
            && (nonce.insatiable || claims["nonce"] != nonce.text())
        {
            nonce.generation += u64::from(nonce.insatiable);
            return refused("use_dpop_nonce", "use the nonce in DPoP-Nonce");
        }
        self.use_once("proof", &claims)
            .or_else(|why| refused("invalid_dpop_proof", why))?;
        let bare = format!(
            r#"{{"crv":"Ed25519","kty":"OKP","x":"{}"}}"#,
            jwk["x"].as_str().unwrap()
        );
        Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(bare)))
    }

    fn use_once(&mut self, kind: &str, claims: &Value) -> Result<(), String> {
        let Some(id) = claims["jti"].as_str() else {
            return Err("no jti".to_owned());
        };
        if self.used.insert(format!("{kind} {id}")) {
            Ok(())
        } else {
            Err("jti already used".to_owned())
        }
    }

    fn name(&mut self, kind: &str) -> String {
        self.issued += 1;
        format!("{kind}-{}", self.issued)
    }

    fn push(&mut self, request: &Received) -> Result<Value, Refused> {
        self.authenticate(request)?;
        if request.field("redirect_uri") != REDIRECT_URL
            || request.field("response_type") != "code"
            || request.field("code_challenge_method") != "S256"
            || request.field("code_challenge").is_empty()
        {
            return refused("invalid_request", "not a sign-in request with PKCE");
        }
        let uri = self.name("urn:ietf:params:oauth:request_uri:r");
        self.pushed.insert(uri.clone(), request.form.clone());
        Ok(json!({ "request_uri": uri, "expires_in": 60 }))
    }

    fn authorize(&mut self, request: &Received) -> Result<Value, Refused> {
        let pushed = request
            .query
            .get("request_uri")
            .filter(|_| {
                request
                    .query
                    .get("client_id")
                    .is_some_and(|id| id == CLIENT_ID)
            })
            .and_then(|uri| self.pushed.remove(uri));
        let Some(pushed) = pushed else {
            return refused("invalid_request", "the request was not pushed");
        };
        let code = self.name("code");
        self.codes.insert(code.clone(), pushed);
        Ok(json!({ "code": code }))
    }

    fn device(&mut self, request: &Received) -> Result<Value, Refused> {
        self.authenticate(request)?;
        let code = self.name("device");
        self.codes.insert(code.clone(), request.form.clone());
        Ok(json!({
            "device_code": code,
            "user_code": "ABCD",
            "verification_uri": format!("{}/activate", self.issuer),
            "expires_in": 600,
            "interval": 5,
        }))
    }

    /// Trades a code for an ID token. A device code counts as approved.
    fn token(&mut self, request: &Received) -> Result<Value, Refused> {
        self.authenticate(request)?;
        let key = self.proven_key(request)?;
        let code = match request.field("grant_type") {
            "authorization_code" => request.field("code"),
            _ => request.field("device_code"),
        };
        let Some(asked) = self.codes.remove(code) else {
            return refused("invalid_grant", "no such code");
        };
        if let Some(challenge) = asked.get("code_challenge") {
            let answer = URL_SAFE_NO_PAD.encode(Sha256::digest(request.field("code_verifier")));
            if answer != *challenge || request.field("redirect_uri") != asked["redirect_uri"] {
                return refused("invalid_grant", "wrong verifier or redirect_uri");
            }
            if asked.get("dpop_jkt") != Some(&key) {
                return refused("invalid_grant", "the code belongs to another key");
            }
        }
        let now = chrono::Utc::now().timestamp();
        let mut claims = json!({
            "iss": self.issuer, "aud": CLIENT_ID, "sub": "ada", "iat": now, "exp": now + 300,
            "groups": ["beam-admin"],
        });
        if let Some(nonce) = asked.get("nonce") {
            claims["nonce"] = nonce.as_str().into();
        }
        Ok(json!({
            "access_token": "access",
            "token_type": self.token_type,
            "id_token": signed(&claims),
        }))
    }
}

impl Nonce {
    fn text(&self) -> String {
        format!("nonce-{}", self.generation)
    }
}

/// The key ID tokens are signed with.
fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn signing_jwk() -> Value {
    json!({
        "kty": "OKP", "crv": "Ed25519", "use": "sig", "alg": "EdDSA", "kid": "strict",
        "x": URL_SAFE_NO_PAD.encode(signing_key().verifying_key().as_bytes()),
    })
}

fn signed(claims: &Value) -> String {
    let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let text = format!(
        "{}.{}",
        encode(&json!({ "alg": "EdDSA", "kid": "strict", "typ": "JWT" })),
        encode(claims)
    );
    let signature = signing_key().sign(text.as_bytes()).to_bytes();
    format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn decode(part: &str) -> Option<Value> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}

/// The header and claims of a compact JWS, if the key `key_of` finds for its
/// header signed it.
fn verified(jws: &str, key_of: impl Fn(&Value) -> Option<String>) -> Option<(Value, Value)> {
    let (text, signature) = jws.rsplit_once('.')?;
    let (header, claims) = text.split_once('.')?;
    let (header, claims) = (decode(header)?, decode(claims)?);
    let key = URL_SAFE_NO_PAD.decode(key_of(&header)?).ok()?;
    let key = VerifyingKey::from_bytes(&key.try_into().ok()?).ok()?;
    let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?;
    key.verify_strict(text.as_bytes(), &signature).ok()?;
    Some((header, claims))
}
