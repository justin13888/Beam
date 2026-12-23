//! The round trip every field-less enum carried as a parameter value must
//! make: the values its `Schema` lists are exactly the text its `FromStr`
//! reads and its `Display` writes, spelled as serde spells them.
//!
//! The values come from the derived schema's `enum`, never a list written
//! here, so a variant added to the type is checked without touching this file.

use kynos::schema::{ParamValue, Schema, registry::Registry};
use serde::{Serialize, de::DeserializeOwned};

/// The values `T`'s own schema body lists in its `enum`, in declaration order.
pub(crate) fn schema_values<T: Schema>() -> Vec<String> {
    let schema = T::schema(&mut Registry::new());
    let schema = serde_json::to_value(&schema).expect("the schema serializes");
    let name = std::any::type_name::<T>();
    let values: Vec<String> = schema["enum"]
        .as_array()
        .unwrap_or_else(|| panic!("{name} is described as an enumeration: {schema}"))
        .iter()
        .map(|value| value.as_str().expect("a string value").to_owned())
        .collect();
    assert!(!values.is_empty(), "{name} describes no values");
    values
}

/// Every value `T`'s schema lists parses, reads back through `Display` and
/// serde spelled identically, and names a distinct variant; text the schema
/// does not list -- a near miss, a different case, nothing at all -- is
/// refused rather than read as some variant.
pub(crate) fn assert_param_value_round_trips<T>()
where
    T: ParamValue + Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let name = std::any::type_name::<T>();
    let values = schema_values::<T>();
    let mut parsed_all: Vec<T> = Vec::with_capacity(values.len());

    for wire in &values {
        let parsed: T = wire
            .parse()
            .unwrap_or_else(|err| panic!("{name}: `{wire}` is refused: {err}"));
        assert_eq!(parsed.to_string(), *wire, "{name}: Display disagrees");
        assert_eq!(
            serde_json::to_value(&parsed).expect("serializes"),
            serde_json::Value::String(wire.clone()),
            "{name}: serde spells `{wire}` differently"
        );
        let deserialized: T = serde_json::from_value(serde_json::Value::String(wire.clone()))
            .unwrap_or_else(|err| panic!("{name}: serde refuses `{wire}`: {err}"));
        assert_eq!(
            deserialized, parsed,
            "{name}: serde reads `{wire}` differently"
        );
        assert!(
            !parsed_all.contains(&parsed),
            "{name}: `{wire}` names a variant another value already named"
        );
        parsed_all.push(parsed);
    }

    let unlisted = values
        .iter()
        .flat_map(|wire| [format!("{wire}x"), format!(" {wire}"), wire.to_uppercase()])
        .chain([String::new()])
        .filter(|candidate| !values.contains(candidate));
    for candidate in unlisted {
        assert!(
            candidate.parse::<T>().is_err(),
            "{name}: `{candidate}` is not in the schema's enum but parses"
        );
    }
}
