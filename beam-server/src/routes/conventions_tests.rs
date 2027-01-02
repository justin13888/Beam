//! The `/v1` wire conventions, asserted against the document the server
//! exports (issue #190).
//!
//! Every generated client -- the web SPA's types, `beam-client-core`, and the
//! Android and Apple apps above it -- is derived from this document, so a shape
//! it gets wrong is a shape every client inherits. These rules are what "the
//! `/v1` contract is consistent" means, checked rather than hoped for:
//!
//! * **R1** every enum value, and every `const`, is `snake_case`
//!   (`^[a-z][a-z0-9_]*$`), so no client has to guess whether a value is
//!   `H264`, `Known` or `next_up`. A problem document's `type` is a URI by
//!   RFC 9457, not a value from a set; `taxonomy_tests` governs it;
//! * **R2** no schema is named with a `Dto` or `Response` suffix -- the name
//!   is the thing on the wire, not the layer that produced it;
//! * **R2b** no two enums carry the same set of values. Two schemas meaning
//!   one thing (`AdminLogLevelDto` and `AdminEventLevelDto` were both
//!   `info`/`warning`/`error`) become two generated types a client has to
//!   convert between for nothing;
//! * **R4** every identifier -- a value named `id` or `*_id` -- is a UUID
//!   (`format: uuid`), in a body and in a path or query parameter alike. The
//!   one schema outside it is `ExternalIdentifiers`, which carries *other*
//!   systems' identifiers (an IMDb `tt...`, a numeric TMDB id) in their own
//!   shapes: Beam does not mint them and cannot make them UUIDs;
//! * **R5** a value is named `*_at` if and only if it is an instant
//!   (`format: date-time`); a value naming a day (`date`, `*_date`, `*_on`,
//!   `*_aired`) is a calendar date (`format: date`), not a date-time at a
//!   made-up midnight; and no value is an epoch -- nothing is named
//!   `timestamp`, `*_timestamp`, `*_time`, `*_epoch` or `*_unix`;
//! * **R6** a number measuring a duration, runtime, size, position or length
//!   says its unit: its name ends in `_secs`, `_mins`, `_ms`, `_days`,
//!   `_bytes` or `_count`. `duration` and `runtime` in one schema meaning
//!   seconds and minutes is the ambiguity this closes;
//! * **R3** no response body is a bare JSON array. Every list is a
//!   `*Connection` object -- `items` and `page_info`, and `total` where the
//!   list counts itself -- so it can page, or say it does not, without a
//!   breaking change;
//! * **R8** `info.version` is the release -- `CARGO_PKG_VERSION` -- in the
//!   document served and in both committed copies, which the release workflow
//!   regenerates on the release pull request. `/v1` is the contract's
//!   version; this number only names the build (ADR-0021);
//! * **R9** no `oneOf` or `anyOf` branch is a single-key wrapper -- an object
//!   with exactly one property, that property required, as in
//!   `{"Movie": {...}}`. A variant carries its tag beside its fields
//!   (`{"media_type": "movie", ...}`); a lone `const` property is such a tag,
//!   not a wrapper;
//! * **R10** a `409` or `422` names its problem `type` from Beam's
//!   taxonomy, never leaving it open or `about:blank`: a conflict and an
//!   unprocessable request are the caller's to act on. The one exception is
//!   Kynos's own `422` for a request body that does not decode, which is
//!   `about:blank` on any operation that takes a body.
//!
//! Headers are not asserted: they are transport, described by Kynos rather
//! than by Beam's types (#200 tracks the two Kynos gaps there).
//!
//! R4-R6 read the payload vocabulary: every property of a component schema,
//! however deeply nested, and every path and query parameter. Headers are
//! transport, and so is the `text/event-stream` frame Kynos describes around an
//! SSE payload -- its `id` is the event-stream field of that name, not a Beam
//! identifier; the payload inside it is a component and is read.
//!
//! There are no exceptions in Beam's own types: a schema that cannot comply is
//! changed, not listed here. The Stacks peer protocol is specified in the
//! Stacks repository (ADR-0030), so its [`PROTOCOL_EVENT`] is outside R5 and
//! R9, and its operations name its problem types under R10. The rules are pure functions over a JSON document, so each is
//! also shown to catch a violation in a small document built for the purpose;
//! a rule that could not fail would pass the real document for free.
//!
//! Hermetic: it builds the router's description. Nothing to start, nothing to
//! reach (NFR-201).

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use kynos::openapi::SpecVersion;
    use serde_json::{Value, json};

    use crate::bootstrap::AllowedOrigins;
    use crate::routes::create_router;

    /// The document every client is generated from.
    fn exported_document() -> Value {
        serde_json::to_value(
            create_router(&AllowedOrigins::none())
                .openapi_as(SpecVersion::V3_2)
                .expect("the router exports"),
        )
        .expect("the document serializes")
    }

    /// One JSON-pointer reference token.
    fn token(key: &str) -> String {
        key.replace('~', "~0").replace('/', "~1")
    }

    /// The values a rule over enumerations reads.
    #[derive(Default)]
    struct Enumerations {
        /// Every `enum`, beside the pointer it was found at.
        enums: Vec<(String, Vec<Value>)>,
        /// Every `const`, beside the pointer of the schema carrying it.
        consts: Vec<(String, Value)>,
    }

    /// Every `enum` and `const` in the document, anywhere -- components,
    /// parameters, inline properties.
    fn enumerations(document: &Value) -> Enumerations {
        fn walk(node: &Value, pointer: &str, found: &mut Enumerations) {
            match node {
                Value::Object(object) => {
                    if let Some(Value::Array(values)) = object.get("enum") {
                        found.enums.push((pointer.to_owned(), values.clone()));
                    }
                    if let Some(value) = object.get("const") {
                        found.consts.push((pointer.to_owned(), value.clone()));
                    }
                    for (key, child) in object {
                        walk(child, &format!("{pointer}/{}", token(key)), found);
                    }
                }
                Value::Array(items) => {
                    for (index, child) in items.iter().enumerate() {
                        walk(child, &format!("{pointer}/{index}"), found);
                    }
                }
                _ => {}
            }
        }

        let mut found = Enumerations::default();
        walk(document, "", &mut found);
        found
    }

    fn is_snake_case(value: &str) -> bool {
        let mut chars = value.chars();
        chars.next().is_some_and(|first| first.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }

    /// The media type of an RFC 9457 problem document. Its `type` is a URI by
    /// that RFC -- a `const` per declared problem -- and `taxonomy_tests`
    /// governs its shape; it is an identifier, not a value from a set.
    const PROBLEM_JSON: &str = "/content/application~1problem+json/";

    /// R1: every enum value and `const` that is not a `snake_case` string.
    /// A problem document's `type` URI is not a value R1 reads (see
    /// [`PROBLEM_JSON`]).
    fn r1_violations(document: &Value) -> Vec<String> {
        let Enumerations { enums, consts } = enumerations(document);
        let values = enums
            .into_iter()
            .flat_map(|(pointer, values)| values.into_iter().map(move |v| (pointer.clone(), v)))
            .chain(
                consts
                    .into_iter()
                    .filter(|(pointer, _)| !pointer.contains(PROBLEM_JSON)),
            );
        values
            .filter_map(|(pointer, value)| match &value {
                Value::String(text) if is_snake_case(text) => None,
                Value::Null => None,
                other => Some(format!("{pointer}: {other}")),
            })
            .collect()
    }

    /// R2: every component schema whose name ends in `Dto` or `Response`.
    fn r2_violations(document: &Value) -> Vec<String> {
        document
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|schemas| schemas.keys())
            .filter(|name| name.ends_with("Dto") || name.ends_with("Response"))
            .cloned()
            .collect()
    }

    /// R2b: every set of enum values that more than one enum carries, with
    /// the pointers that carry it. Order is ignored, and so is a `null` a
    /// nullable enum adds -- neither makes two enums mean different things.
    fn r2b_violations(document: &Value) -> Vec<String> {
        let mut by_values: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
        for (pointer, values) in enumerations(document).enums {
            let mut key: Vec<String> = values
                .iter()
                .filter(|value| !value.is_null())
                .map(Value::to_string)
                .collect();
            key.sort();
            key.dedup();
            by_values.entry(key).or_default().push(pointer);
        }
        by_values
            .into_iter()
            .filter(|(_, pointers)| pointers.len() > 1)
            .map(|(values, pointers)| format!("[{}] at {pointers:?}", values.join(", ")))
            .collect()
    }

    /// One named value of the payload vocabulary.
    struct Named {
        pointer: String,
        name: String,
        /// The component schema it belongs to; `None` for a parameter.
        component: Option<String>,
        schema: Value,
    }

    /// Every named value R4-R6 read: each property of each component schema,
    /// however deeply nested (inline objects, array items, composed
    /// branches), and each path and query parameter of each operation.
    fn named_values(document: &Value) -> Vec<Named> {
        fn properties(node: &Value, pointer: &str, component: &str, found: &mut Vec<Named>) {
            match node {
                Value::Object(object) => {
                    if let Some(Value::Object(props)) = object.get("properties") {
                        for (name, schema) in props {
                            found.push(Named {
                                pointer: format!("{pointer}/properties/{}", token(name)),
                                name: name.clone(),
                                component: Some(component.to_owned()),
                                schema: schema.clone(),
                            });
                        }
                    }
                    for (key, child) in object {
                        properties(
                            child,
                            &format!("{pointer}/{}", token(key)),
                            component,
                            found,
                        );
                    }
                }
                Value::Array(items) => {
                    for (index, child) in items.iter().enumerate() {
                        properties(child, &format!("{pointer}/{index}"), component, found);
                    }
                }
                _ => {}
            }
        }

        let mut found = Vec::new();
        for (component, schema) in document
            .pointer("/components/schemas")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let pointer = format!("/components/schemas/{}", token(component));
            properties(schema, &pointer, component, &mut found);
        }
        for (path, item) in document
            .get("paths")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for (method, operation) in item.as_object().into_iter().flatten() {
                let parameters = operation.get("parameters").and_then(Value::as_array);
                for (index, parameter) in parameters.into_iter().flatten().enumerate() {
                    let located = parameter
                        .get("in")
                        .and_then(Value::as_str)
                        .is_some_and(|location| location == "path" || location == "query");
                    if let (true, Some(name), Some(schema)) = (
                        located,
                        parameter.get("name").and_then(Value::as_str),
                        parameter.get("schema"),
                    ) {
                        found.push(Named {
                            pointer: format!("/paths/{}/{method}/parameters/{index}", token(path)),
                            name: name.to_owned(),
                            component: None,
                            schema: schema.clone(),
                        });
                    }
                }
            }
        }
        found
    }

    /// The concrete schemas a value can take: `$ref`s followed, `anyOf`,
    /// `oneOf` and `allOf` branches opened, and the `null` of a nullable value
    /// dropped. A nullable UUID is a UUID.
    fn leaves(document: &Value, schema: &Value) -> Vec<Value> {
        fn collect(document: &Value, schema: &Value, depth: u8, found: &mut Vec<Value>) {
            // A cycle is a recursive type, which no scalar rule reads through.
            if depth > 16 {
                return;
            }
            if let Some(target) = schema.get("$ref").and_then(Value::as_str) {
                if let Some(resolved) = target
                    .strip_prefix('#')
                    .and_then(|pointer| document.pointer(pointer))
                {
                    collect(document, resolved, depth + 1, found);
                }
                return;
            }
            let mut composed = false;
            for keyword in ["anyOf", "oneOf", "allOf"] {
                for branch in schema
                    .get(keyword)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    composed = true;
                    collect(document, branch, depth + 1, found);
                }
            }
            if composed || schema.get("type") == Some(&json!("null")) {
                return;
            }
            found.push(schema.clone());
        }

        let mut found = Vec::new();
        collect(document, schema, 0, &mut found);
        found
    }

    fn has_type(leaf: &Value, wanted: &str) -> bool {
        match leaf.get("type") {
            Some(Value::String(one)) => one == wanted,
            Some(Value::Array(many)) => many.iter().any(|t| t == wanted),
            _ => false,
        }
    }

    fn format_of(leaf: &Value) -> Option<&str> {
        leaf.get("format").and_then(Value::as_str)
    }

    /// Whether every concrete shape of `named` has `format`.
    fn always_formatted(document: &Value, named: &Named, format: &str) -> bool {
        let leaves = leaves(document, &named.schema);
        !leaves.is_empty() && leaves.iter().all(|leaf| format_of(leaf) == Some(format))
    }

    fn sometimes_formatted(document: &Value, named: &Named, format: &str) -> bool {
        leaves(document, &named.schema)
            .iter()
            .any(|leaf| format_of(leaf) == Some(format))
    }

    /// The schemas whose properties are other systems' identifiers, in their
    /// own shapes (see R4 above): the metadata providers', and an account as
    /// the Stacks peer protocol names it, opaque to the other server.
    const EXTERNAL_IDENTIFIERS: [&str; 2] = ["ExternalIdentifiers", "LinkAccount"];

    /// R4: every `id` or `*_id` that is not always `format: uuid`.
    fn r4_violations(document: &Value) -> Vec<String> {
        named_values(document)
            .into_iter()
            .filter(|named| named.name == "id" || named.name.ends_with("_id"))
            .filter(|named| {
                !named
                    .component
                    .as_deref()
                    .is_some_and(|component| EXTERNAL_IDENTIFIERS.contains(&component))
            })
            .filter(|named| !always_formatted(document, named, "uuid"))
            .map(|named| named.pointer)
            .collect()
    }

    /// Names that say a value is a day.
    fn names_a_day(name: &str) -> bool {
        name == "date"
            || name.ends_with("_date")
            || name.ends_with("_on")
            || name.ends_with("_aired")
    }

    /// Names an epoch travels under.
    fn names_an_epoch(name: &str) -> bool {
        name == "timestamp"
            || ["_timestamp", "_time", "_epoch", "_unix"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    }

    /// A change as the Stacks peer protocol writes it: its instant is `at`, and
    /// each kind of change is an optional member, so that a new kind is added
    /// without breaking the other server.
    const PROTOCOL_EVENT: &str = "LinkEvent";

    /// R5: every `*_at` that is not always an instant, every instant not named
    /// `*_at`, every day not a `format: date`, and every epoch-named value.
    fn r5_violations(document: &Value) -> Vec<String> {
        let mut violations = Vec::new();
        for named in named_values(document) {
            let Named { pointer, name, .. } = &named;
            if named.component.as_deref() == Some(PROTOCOL_EVENT) {
                continue;
            }
            if name.ends_with("_at") && !always_formatted(document, &named, "date-time") {
                violations.push(format!("{pointer}: named *_at but not a date-time"));
            }
            if !name.ends_with("_at") && sometimes_formatted(document, &named, "date-time") {
                violations.push(format!("{pointer}: a date-time not named *_at"));
            }
            if names_a_day(name) && !always_formatted(document, &named, "date") {
                violations.push(format!("{pointer}: names a day but is not a date"));
            }
            if names_an_epoch(name) {
                violations.push(format!("{pointer}: named as an epoch"));
            }
        }
        violations
    }

    /// The quantities R6 wants a unit on.
    const QUANTITIES: [&str; 5] = ["duration", "runtime", "size", "position", "length"];
    /// The suffixes that name a unit.
    const UNIT_SUFFIXES: [&str; 6] = ["_secs", "_mins", "_ms", "_days", "_bytes", "_count"];

    /// R6: every number measuring one of [`QUANTITIES`] whose name ends in
    /// none of [`UNIT_SUFFIXES`].
    fn r6_violations(document: &Value) -> Vec<String> {
        named_values(document)
            .into_iter()
            .filter(|named| named.name.split('_').any(|word| QUANTITIES.contains(&word)))
            .filter(|named| {
                leaves(document, &named.schema)
                    .iter()
                    .any(|leaf| has_type(leaf, "integer") || has_type(leaf, "number"))
            })
            .filter(|named| {
                !UNIT_SUFFIXES
                    .iter()
                    .any(|suffix| named.name.ends_with(suffix))
            })
            .map(|named| named.pointer)
            .collect()
    }

    /// Follow `schema`'s `$ref`s to the schema they name.
    fn resolved<'a>(document: &'a Value, mut schema: &'a Value) -> &'a Value {
        for _ in 0..16 {
            match schema
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|target| target.strip_prefix('#'))
                .and_then(|pointer| document.pointer(pointer))
            {
                Some(target) => schema = target,
                None => break,
            }
        }
        schema
    }

    /// One response of one operation: `(pointer, status, response,
    /// operation)`.
    fn responses(document: &Value) -> Vec<(String, String, &Value, &Value)> {
        let mut found = Vec::new();
        for (path, item) in document
            .get("paths")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for (method, operation) in item.as_object().into_iter().flatten() {
                for (status, response) in operation
                    .get("responses")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    found.push((
                        format!("/paths/{}/{method}/responses/{status}", token(path)),
                        status.clone(),
                        response,
                        operation,
                    ));
                }
            }
        }
        found
    }

    /// R3: every response body that is a bare JSON array. A list is a
    /// `*Connection` object, so it can grow `page_info` and `total` without a
    /// breaking change.
    fn r3_violations(document: &Value) -> Vec<String> {
        let mut violations = Vec::new();
        for (pointer, _, response, _) in responses(document) {
            for (media_type, content) in response
                .get("content")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let Some(schema) = content.get("schema") else {
                    continue;
                };
                if has_type(resolved(document, schema), "array") {
                    violations.push(format!("{pointer}/content/{}", token(media_type)));
                }
            }
        }
        violations
    }

    /// The problem `type`s one branch of a problem response can carry: the
    /// `const` it narrows `type` to, or `None` for a branch that leaves it
    /// open.
    fn problem_branch_types(document: &Value, schema: &Value) -> Vec<Option<String>> {
        let schema = resolved(document, schema);
        if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
            return branches
                .iter()
                .flat_map(|branch| problem_branch_types(document, branch))
                .collect();
        }
        let narrowed = |node: &Value| {
            node.pointer("/properties/type/const")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let named = narrowed(schema).or_else(|| {
            schema
                .get("allOf")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find_map(|part| narrowed(resolved(document, part)))
        });
        vec![named]
    }

    /// R10: every `409` or `422` whose problem `type` is not a named Beam
    /// code -- left open, or `about:blank`. A conflict and an unprocessable
    /// request are the caller's to act on, so each says which. The one
    /// `about:blank` allowed is Kynos's own rejection of a body that does not
    /// decode, a `422` on an operation that takes one.
    fn r10_violations(document: &Value) -> Vec<String> {
        use crate::routes::api_error::ERROR_BASE;

        let mut violations = Vec::new();
        for (pointer, status, response, operation) in responses(document) {
            if status != "409" && status != "422" {
                continue;
            }
            let takes_a_body = operation.get("requestBody").is_some();
            let Some(schema) = response.pointer("/content/application~1problem+json/schema") else {
                violations.push(format!("{pointer}: not a problem document"));
                continue;
            };
            for named in problem_branch_types(document, schema) {
                match named.as_deref() {
                    Some(uri) if uri.starts_with(ERROR_BASE) => {}
                    Some(uri)
                        if uri.starts_with(stacks_link::wire::problems::BASE)
                            && pointer.starts_with("/paths/~1v1~1peer~1") => {}
                    Some("about:blank") if status == "422" && takes_a_body => {}
                    Some(other) => violations.push(format!("{pointer}: {other}")),
                    None => violations.push(format!("{pointer}: an open problem type")),
                }
            }
        }
        violations
    }

    /// Whether `branch` is a single-key wrapper: an object with exactly one
    /// property, and that property required -- `{"Movie": {...}}`, where the
    /// key is the tag and the payload sits one level down.
    fn is_single_key_wrapper(document: &Value, branch: &Value) -> bool {
        let branch = resolved(document, branch);
        let Some(properties) = branch.get("properties").and_then(Value::as_object) else {
            return false;
        };
        let mut keys = properties.keys();
        let (Some(only), None) = (keys.next(), keys.next()) else {
            return false;
        };
        // A lone `const` is the tag itself -- a unit variant under an internal
        // tag (`{"media_type": "movie"}`) -- not a key wrapping a payload.
        let is_tag = properties[only].get("const").is_some();
        !is_tag
            && branch
                .get("required")
                .and_then(Value::as_array)
                .is_some_and(|required| required.iter().any(|name| name == only))
    }

    /// R9: every `oneOf` or `anyOf` branch, anywhere in the document, that is a
    /// single-key wrapper. A variant is told apart by a tag beside its fields
    /// (`{"media_type": "movie", ...}`), so every client reads one shape
    /// rather than unwrapping a key it has to know in advance.
    fn r9_violations(document: &Value) -> Vec<String> {
        fn walk(document: &Value, node: &Value, pointer: &str, found: &mut Vec<String>) {
            match node {
                Value::Object(object) => {
                    for keyword in ["oneOf", "anyOf"] {
                        for (index, branch) in object
                            .get(keyword)
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .enumerate()
                        {
                            if is_single_key_wrapper(document, branch) {
                                found.push(format!("{pointer}/{keyword}/{index}"));
                            }
                        }
                    }
                    for (key, child) in object {
                        walk(document, child, &format!("{pointer}/{}", token(key)), found);
                    }
                }
                Value::Array(items) => {
                    for (index, child) in items.iter().enumerate() {
                        walk(document, child, &format!("{pointer}/{index}"), found);
                    }
                }
                _ => {}
            }
        }

        let mut found = Vec::new();
        walk(document, document, "", &mut found);
        let protocols = format!("/components/schemas/{PROTOCOL_EVENT}/");
        found.retain(|pointer| !pointer.starts_with(&protocols));
        found
    }

    /// The committed copies of the document every client is generated from,
    /// by path. The release workflow regenerates both on the release pull
    /// request, after release-please bumps `Cargo.toml`.
    const COMMITTED_DOCUMENTS: [(&str, &str); 2] = [
        (
            "beam-web/openapi.json",
            include_str!("../../../beam-web/openapi.json"),
        ),
        (
            "beam-client-core/api/openapi.json",
            include_str!("../../../beam-client-core/api/openapi.json"),
        ),
    ];

    /// R8: each document, by name, whose `info.version` is not the release's,
    /// `CARGO_PKG_VERSION`.
    fn r8_violations<'a>(documents: impl IntoIterator<Item = (&'a str, Value)>) -> Vec<String> {
        documents
            .into_iter()
            .filter_map(|(name, document)| {
                let version = document.pointer("/info/version").and_then(Value::as_str);
                (version != Some(env!("CARGO_PKG_VERSION"))).then(|| {
                    format!(
                        "{name}: info.version is {version:?}, not {:?}",
                        env!("CARGO_PKG_VERSION")
                    )
                })
            })
            .collect()
    }

    /// The pointers of every named value -- what the vacuity guards below
    /// check a known conforming value is among.
    fn named_pointers(document: &Value) -> Vec<String> {
        named_values(document)
            .into_iter()
            .map(|named| named.pointer)
            .collect()
    }

    #[test]
    fn r1_every_enum_value_and_const_is_snake_case() {
        let document = exported_document();
        let found = enumerations(&document);
        assert!(
            found
                .enums
                .iter()
                .any(|(pointer, _)| pointer == "/components/schemas/LogLevel"),
            "the walk did not find LogLevel's enum, so it is not reading the document"
        );
        let violations = r1_violations(&document);
        assert!(
            violations.is_empty(),
            "enum and const values must match ^[a-z][a-z0-9_]*$:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r2_no_schema_name_carries_a_dto_or_response_suffix() {
        let document = exported_document();
        assert!(
            document
                .pointer("/components/schemas")
                .and_then(Value::as_object)
                .is_some_and(|schemas| !schemas.is_empty()),
            "the document names no schemas, so the rule would pass vacuously"
        );
        let violations = r2_violations(&document);
        assert!(
            violations.is_empty(),
            "schema names must not end in Dto or Response: {violations:?}"
        );
    }

    #[test]
    fn r2b_no_two_enums_share_a_value_set() {
        let violations = r2b_violations(&exported_document());
        assert!(
            violations.is_empty(),
            "two enums with one value set are one enum:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r4_every_identifier_is_a_uuid() {
        let document = exported_document();
        let named = named_pointers(&document);
        for known in [
            "/components/schemas/Library/properties/id",
            "/paths/~1v1~1media~1{id}/get/parameters/0",
        ] {
            assert!(
                named.iter().any(|pointer| pointer == known),
                "the walk did not reach {known}, so it is not reading the document"
            );
        }
        let violations = r4_violations(&document);
        assert!(
            violations.is_empty(),
            "id and *_id must be format uuid:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r5_instants_are_named_at_and_days_are_dates() {
        let document = exported_document();
        let named = named_pointers(&document);
        for known in [
            "/components/schemas/SessionSummary/properties/created_at",
            "/components/schemas/MovieMetadata/properties/release_date",
        ] {
            assert!(
                named.iter().any(|pointer| pointer == known),
                "the walk did not reach {known}, so it is not reading the document"
            );
        }
        let violations = r5_violations(&document);
        assert!(
            violations.is_empty(),
            "*_at if and only if date-time; days are dates; no epochs:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r6_every_measured_number_names_its_unit() {
        let document = exported_document();
        let named = named_pointers(&document);
        for known in [
            "/components/schemas/MediaSource/properties/duration_secs",
            "/components/schemas/MovieMetadata/properties/runtime_mins",
        ] {
            assert!(
                named.iter().any(|pointer| pointer == known),
                "the walk did not reach {known}, so it is not reading the document"
            );
        }
        let violations = r6_violations(&document);
        assert!(
            violations.is_empty(),
            "a duration, runtime, size, position or length names its unit ({}):\n{}",
            UNIT_SUFFIXES.join(", "),
            violations.join("\n")
        );
    }

    #[test]
    fn r3_no_response_is_a_bare_array() {
        let document = exported_document();
        let read: Vec<String> = responses(&document)
            .into_iter()
            .map(|(pointer, ..)| pointer)
            .collect();
        assert!(
            read.iter()
                .any(|pointer| pointer == "/paths/~1v1~1libraries/get/responses/200"),
            "the walk did not reach listLibraries' 200, so it is not reading the document"
        );
        let violations = r3_violations(&document);
        assert!(
            violations.is_empty(),
            "a list is a *Connection object, never a bare array:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r8_the_document_names_the_release() {
        let committed = COMMITTED_DOCUMENTS.map(|(name, text)| {
            (
                name,
                serde_json::from_str::<Value>(text).expect("a committed document is JSON"),
            )
        });
        let violations = r8_violations(
            [("the exported document", exported_document())]
                .into_iter()
                .chain(committed),
        );
        assert!(
            violations.is_empty(),
            "info.version is the release, in the document served and in both committed copies \
             (the release workflow regenerates them on the release pull request):\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r9_no_variant_is_a_single_key_wrapper() {
        let document = exported_document();
        assert!(
            document
                .pointer("/components/schemas/MediaMetadata/oneOf")
                .and_then(Value::as_array)
                .is_some_and(|branches| branches.len() == 2),
            "MediaMetadata is no longer a two-branch oneOf, so the rule may not be reading it"
        );
        let violations = r9_violations(&document);
        assert!(
            violations.is_empty(),
            "a variant carries its tag beside its fields, never as a single-key wrapper:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn r10_conflicts_and_unprocessable_requests_are_named() {
        let document = exported_document();
        assert!(
            responses(&document)
                .iter()
                .any(|(_, status, ..)| status == "422"),
            "the walk found no 422, so it is not reading the document"
        );
        let violations = r10_violations(&document);
        assert!(
            violations.is_empty(),
            "a 409 or 422 names its Beam problem type (Kynos's body rejection aside):\n{}",
            violations.join("\n")
        );
    }

    /// R3, R8 and R10, each shown to fire on the violation it exists for and
    /// to stay quiet on the shape it allows.
    #[test]
    fn r3_r8_and_r10_catch_the_violations_they_name() {
        let named = |code: &str| {
            json!({ "allOf": [
                { "$ref": "#/components/schemas/Problem" },
                { "properties": { "type": {
                    "const": format!("https://beam.justinchung.net/reference/errors/#{code}")
                }}},
            ]})
        };
        let blank = json!({ "allOf": [
            { "$ref": "#/components/schemas/Problem" },
            { "properties": { "type": { "const": "about:blank" } } },
        ]});
        let problem = |schema: Value| json!({ "content": { "application/problem+json": { "schema": schema } } });
        let violating = json!({
            "info": { "version": "1.0.0" },
            "components": { "schemas": {
                "Problem": { "type": "object" },
                "Libraries": { "type": "array", "items": { "type": "object" } },
            }},
            "paths": {
                "/v1/libraries": { "get": { "responses": {
                    "200": { "content": { "application/json": {
                        "schema": { "$ref": "#/components/schemas/Libraries" }
                    }}},
                }}},
                "/v1/sessions": { "get": { "responses": {
                    "200": { "content": { "application/json": {
                        "schema": { "type": "array", "items": { "type": "object" } }
                    }}},
                    "409": problem(json!({ "$ref": "#/components/schemas/Problem" })),
                }}},
                "/v1/admin/libraries": { "post": {
                    "requestBody": { "content": {} },
                    "responses": {
                        "409": problem(json!({ "oneOf": [blank.clone(), named("library-path-overlaps-library")] })),
                    },
                }},
                "/v1/admin/scan": { "post": { "responses": {
                    "422": problem(blank.clone()),
                }}},
            }
        });
        let mut r3 = r3_violations(&violating);
        r3.sort();
        assert_eq!(
            r3,
            vec![
                "/paths/~1v1~1libraries/get/responses/200/content/application~1json".to_owned(),
                "/paths/~1v1~1sessions/get/responses/200/content/application~1json".to_owned(),
            ],
            "an inline array and a $ref to one are both caught"
        );
        let mut r10 = r10_violations(&violating);
        r10.sort();
        assert_eq!(
            r10,
            vec![
                "/paths/~1v1~1admin~1libraries/post/responses/409: about:blank".to_owned(),
                "/paths/~1v1~1admin~1scan/post/responses/422: about:blank".to_owned(),
                "/paths/~1v1~1sessions/get/responses/409: an open problem type".to_owned(),
            ],
            "about:blank on a 409, about:blank on a 422 with no body to reject, and an open \
             type are each caught"
        );
        assert_eq!(
            r8_violations([
                ("a hard-coded version", violating.clone()),
                ("no version", json!({ "info": {} })),
            ]),
            vec![
                format!(
                    "a hard-coded version: info.version is Some(\"1.0.0\"), not {:?}",
                    env!("CARGO_PKG_VERSION")
                ),
                format!(
                    "no version: info.version is None, not {:?}",
                    env!("CARGO_PKG_VERSION")
                ),
            ]
        );

        let conforming = json!({
            "info": { "version": env!("CARGO_PKG_VERSION") },
            "components": { "schemas": {
                "Problem": { "type": "object" },
                "LibraryConnection": { "type": "object", "properties": {
                    "items": { "type": "array", "items": { "type": "object" } },
                }},
            }},
            "paths": {
                "/v1/libraries": { "get": { "responses": {
                    "200": { "content": { "application/json": {
                        "schema": { "$ref": "#/components/schemas/LibraryConnection" }
                    }}},
                }}},
                "/v1/admin/libraries": { "post": {
                    "requestBody": { "content": {} },
                    "responses": {
                        "409": problem(named("library-path-overlaps-library")),
                        "422": problem(json!({ "oneOf": [blank, named("validation-failed")] })),
                    },
                }},
            }
        });
        assert!(r3_violations(&conforming).is_empty());
        assert!(r10_violations(&conforming).is_empty());
        assert!(r8_violations([("conforming", conforming)]).is_empty());
    }

    /// Each rule, shown to fire on the violation it exists for and to stay
    /// quiet on the shape it allows.
    #[test]
    fn each_rule_catches_the_violation_it_names() {
        let violating = json!({
            "components": { "schemas": {
                "OutputVideoCodec": { "type": "string", "enum": ["H264", "av1"] },
                "FileIndexStatus": { "type": "string", "enum": ["known", "2nd", "not-found"] },
                "AdminLogLevelDto": { "type": "string", "enum": ["info", "warning", "error"] },
                "AdminEventLevel": { "type": "string", "enum": ["error", "info", "warning"] },
                "MeResponse": { "type": "object" },
                "MovieTag": { "type": "string", "const": "Movie" },
            }},
            "paths": { "/v1/things": { "get": {
                "parameters": [
                    { "name": "level", "in": "query",
                      "schema": { "type": ["string", "null"], "enum": ["warning", "info", "error", null] } }
                ],
                "responses": { "404": { "content": { "application/problem+json": { "schema": {
                    "properties": { "type": {
                        "const": "https://beam.justinchung.net/reference/errors/#thing-not-found"
                    }}
                }}}}}
            }}}
        });

        let mut r1 = r1_violations(&violating);
        r1.sort();
        assert_eq!(
            r1,
            vec![
                "/components/schemas/FileIndexStatus: \"2nd\"".to_owned(),
                "/components/schemas/FileIndexStatus: \"not-found\"".to_owned(),
                "/components/schemas/MovieTag: \"Movie\"".to_owned(),
                "/components/schemas/OutputVideoCodec: \"H264\"".to_owned(),
            ],
            "PascalCase, a leading digit, a hyphen and a PascalCase const are each caught; \
             null is not a value, and a problem type is a URI"
        );

        let mut r2 = r2_violations(&violating);
        r2.sort();
        assert_eq!(r2, vec!["AdminLogLevelDto", "MeResponse"]);

        let r2b = r2b_violations(&violating);
        assert_eq!(r2b.len(), 1, "one shared set: {r2b:?}");
        for pointer in [
            "/components/schemas/AdminLogLevelDto",
            "/components/schemas/AdminEventLevel",
            "/paths/~1v1~1things/get/parameters/0/schema",
        ] {
            assert!(
                r2b[0].contains(pointer),
                "{pointer} shares the set regardless of order or nullability: {r2b:?}"
            );
        }

        let conforming = json!({
            "components": { "schemas": {
                "LogLevel": { "type": "string", "enum": ["info", "warning", "error"] },
                "HealthState": { "type": "string", "enum": ["healthy", "degraded"] },
                "CurrentUser": { "type": "object" },
                "MovieTag": { "type": "string", "const": "movie" },
            }}
        });
        assert!(r1_violations(&conforming).is_empty());
        assert!(r2_violations(&conforming).is_empty());
        assert!(r2b_violations(&conforming).is_empty());
    }

    #[test]
    fn r4_catches_an_identifier_that_is_not_a_uuid() {
        let violating = json!({
            "components": { "schemas": {
                "Library": { "type": "object", "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                }},
                "Movie": { "type": "object", "properties": {
                    "file_id": { "type": ["string", "null"] },
                    "parts": { "type": "array", "items": { "type": "object", "properties": {
                        "library_id": { "type": "integer" },
                    }}},
                }},
                "ExternalIdentifiers": { "type": "object", "properties": {
                    "imdb_id": { "type": ["string", "null"] },
                    "tmdb_id": { "type": ["integer", "null"] },
                }},
            }},
            "paths": { "/v1/libraries/{id}": { "get": { "parameters": [
                { "name": "id", "in": "path", "schema": { "type": "string" } },
                { "name": "X-Request-Id", "in": "header", "schema": { "type": "string" } },
            ]}}}
        });
        let mut r4 = r4_violations(&violating);
        r4.sort();
        assert_eq!(
            r4,
            vec![
                "/components/schemas/Library/properties/id".to_owned(),
                "/components/schemas/Movie/properties/file_id".to_owned(),
                "/components/schemas/Movie/properties/parts/items/properties/library_id".to_owned(),
                "/paths/~1v1~1libraries~1{id}/get/parameters/0".to_owned(),
            ],
            "a body id, a nullable *_id, a nested *_id and a path id are caught; \
             ExternalIdentifiers and headers are not read"
        );

        let conforming = json!({
            "components": { "schemas": {
                "LibraryId": { "type": "string", "format": "uuid" },
                "Library": { "type": "object", "properties": {
                    "id": { "$ref": "#/components/schemas/LibraryId" },
                }},
                "Movie": { "type": "object", "properties": {
                    "file_id": { "type": ["string", "null"], "format": "uuid" },
                    "season_id": { "anyOf": [
                        { "$ref": "#/components/schemas/LibraryId" },
                        { "type": "null" },
                    ]},
                }},
            }},
            "paths": { "/v1/libraries/{id}": { "get": { "parameters": [
                { "name": "id", "in": "path", "schema": { "type": "string", "format": "uuid" } },
            ]}}}
        });
        assert!(r4_violations(&conforming).is_empty());
    }

    #[test]
    fn r5_catches_instants_days_and_epochs_named_wrong() {
        let violating = json!({
            "components": { "schemas": {
                "SessionSummary": { "type": "object", "properties": {
                    "created_at": { "type": "integer", "format": "int64" },
                    "last_active": { "type": "string", "format": "date-time" },
                }},
                "AdminEvent": { "type": "object", "properties": {
                    "timestamp": { "type": "string", "format": "date-time" },
                }},
                "Movie": { "type": "object", "properties": {
                    "release_date": { "type": ["string", "null"], "format": "date-time" },
                    "air_date": { "type": ["string", "null"] },
                }},
            }},
        });
        let mut r5 = r5_violations(&violating);
        r5.sort();
        assert_eq!(
            r5,
            vec![
                "/components/schemas/AdminEvent/properties/timestamp: a date-time not named *_at"
                    .to_owned(),
                "/components/schemas/AdminEvent/properties/timestamp: named as an epoch".to_owned(),
                "/components/schemas/Movie/properties/air_date: names a day but is not a date"
                    .to_owned(),
                "/components/schemas/Movie/properties/release_date: a date-time not named *_at"
                    .to_owned(),
                "/components/schemas/Movie/properties/release_date: names a day but is not a date"
                    .to_owned(),
                "/components/schemas/SessionSummary/properties/created_at: named *_at but not a \
                 date-time"
                    .to_owned(),
                "/components/schemas/SessionSummary/properties/last_active: a date-time not \
                 named *_at"
                    .to_owned(),
            ]
        );

        let conforming = json!({
            "components": { "schemas": {
                "SessionSummary": { "type": "object", "properties": {
                    "created_at": { "type": "string", "format": "date-time" },
                    "last_active_at": { "anyOf": [
                        { "type": "string", "format": "date-time" }, { "type": "null" },
                    ]},
                }},
                "Movie": { "type": "object", "properties": {
                    "release_date": { "type": ["string", "null"], "format": "date" },
                    "generated_on": { "type": "string", "format": "date" },
                }},
            }},
            "paths": { "/v1/report": { "get": { "parameters": [
                { "name": "from", "in": "query", "schema": { "type": "string", "format": "date" } },
            ]}}}
        });
        assert!(r5_violations(&conforming).is_empty());
    }

    #[test]
    fn r6_catches_a_measured_number_with_no_unit() {
        let violating = json!({
            "components": { "schemas": {
                "Library": { "type": "object", "properties": {
                    "size": { "type": "integer" },
                }},
                "Movie": { "type": "object", "properties": {
                    "runtime": { "type": ["integer", "null"] },
                    "duration": { "type": ["number", "null"] },
                    "episode_runtime": { "type": ["integer", "null"] },
                }},
            }},
            "paths": { "/v1/things": { "get": { "parameters": [
                { "name": "min_length", "in": "query", "schema": { "type": "integer" } },
            ]}}}
        });
        let mut r6 = r6_violations(&violating);
        r6.sort();
        assert_eq!(
            r6,
            vec![
                "/components/schemas/Library/properties/size".to_owned(),
                "/components/schemas/Movie/properties/duration".to_owned(),
                "/components/schemas/Movie/properties/episode_runtime".to_owned(),
                "/components/schemas/Movie/properties/runtime".to_owned(),
                "/paths/~1v1~1things/get/parameters/0".to_owned(),
            ]
        );

        let conforming = json!({
            "components": { "schemas": {
                "SizeBucket": { "type": "string", "enum": ["under_100_gib"] },
                "Library": { "type": "object", "properties": {
                    "file_count": { "type": "integer" },
                    // A bucket is a label, not a number: its unit is in its values.
                    "total_size": { "$ref": "#/components/schemas/SizeBucket" },
                }},
                "Movie": { "type": "object", "properties": {
                    "runtime_mins": { "type": ["integer", "null"] },
                    "duration_secs": { "type": ["number", "null"] },
                    "size_bytes": { "type": "integer" },
                    "position_secs": { "type": "number" },
                    "retention_days": { "type": "integer" },
                }},
            }},
        });
        assert!(r6_violations(&conforming).is_empty());
    }

    #[test]
    fn r9_catches_a_single_key_wrapper() {
        let violating = json!({
            "components": { "schemas": {
                "MovieMetadata": { "type": "object", "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                }},
                "ShowWrapper": { "type": "object", "required": ["Show"], "properties": {
                    "Show": { "type": "object" },
                }},
                // The externally tagged shape MediaMetadata had before R9.
                "MediaMetadata": { "oneOf": [
                    { "$ref": "#/components/schemas/ShowWrapper" },
                    { "type": "object", "required": ["Movie"], "additionalProperties": false,
                      "properties": { "Movie": { "$ref": "#/components/schemas/MovieMetadata" } } },
                ]},
            }},
            "paths": { "/v1/things": { "get": { "responses": { "200": { "content": {
                "application/json": { "schema": { "anyOf": [
                    { "type": "object", "required": ["Episode"],
                      "properties": { "Episode": { "type": "object" } } },
                    { "type": "null" },
                ]}}
            }}}}}}
        });
        let mut r9 = r9_violations(&violating);
        r9.sort();
        assert_eq!(
            r9,
            vec![
                "/components/schemas/MediaMetadata/oneOf/0".to_owned(),
                "/components/schemas/MediaMetadata/oneOf/1".to_owned(),
                "/paths/~1v1~1things/get/responses/200/content/application~1json/schema/anyOf/0"
                    .to_owned(),
            ],
            "an inline wrapper, a $ref to one, and an anyOf wrapper in a response are caught"
        );

        let conforming = json!({
            "components": { "schemas": {
                "MovieMetadata": { "type": "object", "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                }},
                // The internally tagged shape Kynos describes today.
                "MediaMetadata": {
                    "oneOf": [
                        { "allOf": [
                            { "$ref": "#/components/schemas/MovieMetadata" },
                            { "type": "object", "required": ["media_type"],
                              "properties": { "media_type": { "const": "movie" } } },
                        ]},
                        // A unit variant is its tag alone, not a wrapper.
                        { "type": "object", "required": ["media_type"],
                          "properties": { "media_type": { "const": "unknown" } } },
                        // One optional property wraps nothing.
                        { "type": "object", "properties": { "note": { "type": "string" } } },
                    ],
                    "discriminator": { "propertyName": "media_type" },
                },
                "Holder": { "type": "object", "properties": {
                    "movie": { "anyOf": [
                        { "$ref": "#/components/schemas/MovieMetadata" },
                        { "type": "null" },
                    ]},
                }},
            }},
        });
        assert!(r9_violations(&conforming).is_empty());
    }
}
