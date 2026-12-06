//! The router-to-description contract, asserted rather than mirrored.
//!
//! Under Salvo this file parsed the router's `Debug` box-drawing to compare two
//! independent passes -- a route tree and a `merge_router` document -- that
//! could disagree. Kynos derives both from one walk of `create_router`, so that
//! comparison is now a tautology and the parser that made it is deleted.
//!
//! What is *not* a tautology is below: that the router describes itself with no
//! violations, and that the operation set it describes is the one the committed
//! contract was generated from. The second is the readiness contract's "every
//! registered public endpoint appears exactly once in the exported
//! specification" (ADR-0010), and it is the assertion that turns a route added
//! without regenerating the clients into a failing test rather than a silent
//! contract change.

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use kynos::openapi::{SpecError, SpecVersion};
    use kynos::router::error::RouterError;

    use crate::bootstrap::AllowedOrigins;
    use crate::config::ServerConfig;
    use crate::routes::create_router;

    /// Every method the OpenAPI Path Item Object can carry.
    const METHODS: [&str; 7] = ["get", "put", "post", "delete", "patch", "head", "options"];

    /// The `(path, method)` pairs a document describes.
    fn operations(document: &serde_json::Value) -> BTreeSet<(String, String)> {
        document["paths"]
            .as_object()
            .expect("paths is an object")
            .iter()
            .flat_map(|(path, item)| {
                item.as_object()
                    .expect("a path item is an object")
                    .keys()
                    .filter(|method| METHODS.contains(&method.as_str()))
                    .map(move |method| (path.clone(), method.clone()))
            })
            .collect()
    }

    /// The schemas Beam leaves unconstrained on purpose, by location.
    ///
    /// Each is an `Unchecked<_>` whose field documents why no schema is true of
    /// it. Kynos reports every one as a warning so that none is taken silently;
    /// listing them here is what makes adding another a reviewed change rather
    /// than a new warning nobody reads.
    const UNCHECKED_SCHEMAS: [&str; 1] =
        ["#/components/schemas/AdminLogEntry/properties/details/anyOf/0"];

    /// The router describes itself, with nothing merely tolerated beyond the
    /// waivers in [`UNCHECKED_SCHEMAS`].
    ///
    /// `validate` reports every violation including warnings: a duplicated
    /// `operationId`, two paths differing only in the name of a variable, a
    /// security requirement naming a scheme that was never declared. A router
    /// that cannot describe itself never reaches a listener in `main`, so this
    /// is the same check the process makes at startup -- run without one.
    #[test]
    fn the_router_describes_itself_without_violations() {
        let violations = create_router(&AllowedOrigins::none())
            .validate()
            .expect("the router is describable");

        let (unchecked, other): (Vec<_>, Vec<_>) = violations.into_iter().partition(|violation| {
            violation.error == RouterError::Spec(SpecError::UncheckedSchema)
        });

        assert!(
            other.is_empty(),
            "the router describes itself with violations: {other:#?}"
        );
        assert_eq!(
            unchecked
                .iter()
                .map(|violation| violation.location.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(UNCHECKED_SCHEMAS),
            "the unconstrained schemas are exactly the ones waived on purpose"
        );
    }

    /// The 3.2 export the codegen tasks run cannot fail.
    ///
    /// `mise run codegen:openapi` writes this document and
    /// `codegen:openapi:check` diffs it, so an export that errors breaks a CI
    /// gate rather than a test. Asserting it here names the cause instead.
    #[test]
    fn the_contract_exports_as_openapi_3_2() {
        create_router(&AllowedOrigins::none())
            .openapi_as(SpecVersion::V3_2)
            .expect("the contract exports as OpenAPI 3.2");
    }

    /// The CORS allow-list is the one thing `create_router` takes, and it is
    /// a dispatch-time policy: the document a configured server serves is the
    /// one the export commits, whatever origins the deployment names.
    #[test]
    fn the_document_does_not_depend_on_the_allowed_origins() {
        let document = |origins: &AllowedOrigins| {
            serde_json::to_value(
                create_router(origins)
                    .openapi_as(SpecVersion::V3_2)
                    .expect("the contract exports"),
            )
            .expect("the document serializes")
        };

        let configured = AllowedOrigins::from_config(&ServerConfig {
            web_url: "https://beam.example.com".to_owned(),
            extra_allowed_origins: Some("https://other.example.com".to_owned()),
            ..Default::default()
        });

        assert_eq!(document(&AllowedOrigins::none()), document(&configured));
    }

    /// No operation describes a transport header as one of its parameters
    /// (issue #200).
    ///
    /// The headers a browser or HTTP stack sets on its own -- the ones
    /// `EnforceSameOrigin` and the session record read, plus the forwarding
    /// fields the trusted-proxy policy reads -- are not inputs a client
    /// chooses, and describing them puts an argument for each in every
    /// generated client. The names come from the groups' own `NAMES`, so a
    /// header added to either group is covered without touching this test.
    #[test]
    fn no_operation_describes_a_transport_header() {
        use kynos::extract::params::header::HeaderParams;

        use crate::routes::auth::ClientHeaders;
        use crate::routes::middleware::OriginHeaders;

        let transport: BTreeSet<String> = OriginHeaders::NAMES
            .iter()
            .chain(ClientHeaders::NAMES)
            .chain(&["Forwarded", "X-Forwarded-For", "X-Real-IP"])
            .map(|name| name.to_ascii_lowercase())
            .collect();

        let exported = create_router(&AllowedOrigins::none())
            .openapi_as(SpecVersion::V3_2)
            .expect("the contract exports");
        let exported = serde_json::to_value(&exported).expect("the document serializes");

        let described: BTreeSet<(String, String, String)> = exported["paths"]
            .as_object()
            .expect("paths is an object")
            .iter()
            .flat_map(|(path, item)| {
                item.as_object()
                    .expect("a path item is an object")
                    .iter()
                    .filter(|(method, _)| METHODS.contains(&method.as_str()))
                    .flat_map(move |(method, operation)| {
                        operation["parameters"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|parameter| parameter["in"] == "header")
                            .filter_map(|parameter| parameter["name"].as_str())
                            .map(move |name| (path.clone(), method.clone(), name.to_owned()))
                    })
            })
            .filter(|(_, _, name)| transport.contains(&name.to_ascii_lowercase()))
            .collect();

        assert!(
            described.is_empty(),
            "transport headers described as operation parameters: {described:#?}"
        );
    }

    /// The served document, as JSON.
    fn exported_document() -> serde_json::Value {
        let exported = create_router(&AllowedOrigins::none())
            .openapi_as(SpecVersion::V3_2)
            .expect("the contract exports");
        serde_json::to_value(&exported).expect("the document serializes")
    }

    /// Whether an operation's 403 names a refusal of
    /// [`CrossOriginRejected`](crate::routes::middleware::CrossOriginRejected).
    ///
    /// Kynos describes a status by joining, with `"; "`, the title of every
    /// declaration of it, and each variant's title is its `Display`. The
    /// description is what to read: where a 403 has several problem types the
    /// schema is the bare `Problem`, so the title is the only trace of each.
    fn declares_cross_origin_rejection(operation: &serde_json::Value) -> bool {
        use crate::routes::middleware::CrossOriginRejected;

        let titles = [
            CrossOriginRejected::NotAllowed.to_string(),
            CrossOriginRejected::Malformed.to_string(),
        ];
        operation["responses"]["403"]["description"]
            .as_str()
            .is_some_and(|description| {
                description
                    .split("; ")
                    .any(|title| titles.iter().any(|declared| declared == title))
            })
    }

    /// `EnforceSameOrigin` is declared on every unsafe-method operation and
    /// on no safe-method one (#506).
    ///
    /// A safe method changes no state, so the check never runs on one -- and an
    /// operation that declared its 403 anyway would tell every generated client
    /// to handle a refusal it can never receive. Which methods are safe is
    /// Kynos's `SafeMethods`, the set `v1_group` scopes the check against, and
    /// the operations are the document's own, so an operation mounted outside a
    /// `v1_group` fails here however it was added.
    #[test]
    fn the_same_origin_check_is_declared_on_every_write_and_no_read() {
        use kynos::openapi::Method;
        use kynos::router::group::{MethodSet, SafeMethods};

        let document = exported_document();
        let (mut reads, mut writes) = (0_usize, 0_usize);
        let mut violations = Vec::new();

        for (path, method) in operations(&document) {
            let wire = method.to_ascii_uppercase();
            let parsed = Method::from_wire_str(&wire)
                .unwrap_or_else(|| panic!("{method} {path}: not a method Kynos knows"));
            let declared = declares_cross_origin_rejection(&document["paths"][&path][&method]);

            if SafeMethods::METHODS.contains(parsed) {
                reads += 1;
                if declared {
                    violations.push(format!("{wire} {path} declares a cross-origin 403"));
                }
            } else {
                writes += 1;
                if !declared {
                    violations.push(format!("{wire} {path} does not declare a cross-origin 403"));
                }
            }
        }

        assert!(
            reads > 0 && writes > 0,
            "the document has {reads} safe and {writes} unsafe operations, so one half of \
             the rule would pass vacuously"
        );
        assert!(violations.is_empty(), "{}", violations.join("\n"));
    }

    /// Every `(path, method)` the document lists under `/v1/admin`.
    fn admin_operations(document: &serde_json::Value) -> Vec<(String, String)> {
        operations(document)
            .into_iter()
            .filter(|(path, _)| path.starts_with("/v1/admin/") || path == "/v1/admin")
            .collect()
    }

    /// Every `/v1/admin` operation the document describes demands the session
    /// cookie with the `admin` scope, and nothing weaker -- read from the
    /// document, so an admin operation mounted with `SessionAuth` by mistake
    /// fails here however it was added.
    #[test]
    fn every_admin_path_demands_the_admin_scope() {
        let document = exported_document();
        let admin = admin_operations(&document);
        assert!(!admin.is_empty(), "the document lists admin operations");

        let weaker: Vec<_> = admin
            .iter()
            .filter(|(path, method)| {
                document["paths"][path][method]["security"]
                    != serde_json::json!([{ "BeamSession": ["admin"] }])
            })
            .collect();
        assert!(
            weaker.is_empty(),
            "admin operations that do not demand the admin scope: {weaker:#?}"
        );
    }

    /// The runtime half: every `/v1/admin` operation the document lists, sent
    /// by a signed-in user who is not an administrator through the router
    /// the process serves, is refused with the named 403 -- before any
    /// parameter or body is looked at.
    #[tokio::test]
    async fn every_admin_operation_refuses_a_signed_in_non_administrator() {
        use beam_auth::utils::models::CreateUser;
        use beam_auth::utils::session_store::SessionData;
        use kynos::http::Method as HttpMethod;
        use kynos::http::StatusCode;
        use kynos::test::TestClient;

        let state = crate::routes::test_support::make_app_state();
        let user = state
            .services
            .user_repo
            .create(CreateUser {
                oidc_issuer: "https://idp.test".to_owned(),
                oidc_subject: "regular".to_owned(),
                email: None,
                display_name: "Regular".to_owned(),
                avatar_url: None,
                is_admin: false,
            })
            .await
            .expect("the in-memory user store creates the user");
        let token = state
            .services
            .session_store
            .create(
                &SessionData {
                    user_id: user.id.to_string(),
                    device_hash: "test-device".to_owned(),
                    ip: "127.0.0.1".to_owned(),
                    created_at: chrono::Utc::now().timestamp(),
                    last_active: chrono::Utc::now().timestamp(),
                },
                86_400,
                86_400,
            )
            .await
            .expect("the in-memory session store issues a session");
        let client = TestClient::new(
            create_router(&AllowedOrigins::none())
                .build(state)
                .expect("the router describes itself"),
        );

        let document = exported_document();
        let admin = admin_operations(&document);
        assert!(!admin.is_empty(), "the document lists admin operations");
        for (template, method) in admin {
            // Every path parameter Beam declares is an id.
            let path = template
                .split('/')
                .map(|segment| {
                    if segment.starts_with('{') {
                        uuid::Uuid::nil().to_string()
                    } else {
                        segment.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("/");
            let method: HttpMethod = method
                .to_ascii_uppercase()
                .parse()
                .unwrap_or_else(|_| panic!("{method} is an HTTP method"));
            client
                .method(method, &path)
                .cookie("beam_session", &token)
                .send()
                .await
                .assert_status(StatusCode::FORBIDDEN)
                .assert_problem_type(crate::routes::session_auth::ADMIN_REQUIRED);
        }
    }

    /// The exported operation set is the one the committed contract carries.
    ///
    /// Compared against `beam-web/openapi.json`, which is committed and is what
    /// every generated client is built from. Mounting a route without
    /// regenerating it fails here, which is the point: the alternative is a
    /// server that serves an operation no client knows about.
    ///
    /// The *set*, not the whole document -- `codegen:openapi:check` already
    /// diffs the bytes, and repeating that here would be a second copy of the
    /// same assertion that drifts on its own schedule.
    #[test]
    fn the_exported_operation_set_matches_the_committed_contract() {
        let exported = create_router(&AllowedOrigins::none())
            .openapi_as(SpecVersion::V3_2)
            .expect("the contract exports");
        let exported = serde_json::to_value(&exported).expect("the document serializes");

        let committed: serde_json::Value =
            serde_json::from_str(include_str!("../../../beam-web/openapi.json"))
                .expect("the committed contract parses");

        let (exported, committed) = (operations(&exported), operations(&committed));

        assert_eq!(
            exported,
            committed,
            "the router and the committed contract describe different operations.\n\
             only in the router: {:#?}\n\
             only in the committed contract: {:#?}\n\
             run: mise run codegen:openapi",
            exported.difference(&committed).collect::<Vec<_>>(),
            committed.difference(&exported).collect::<Vec<_>>(),
        );
    }
}
