pub mod admin_claim;
pub mod app_login;
pub mod app_login_store;
pub mod backchannel_logout;
// Shared behavioural contracts. Not `cfg`-gated: the module holds only
// `macro_rules!` definitions, which are inert until invoked, and a
// `#[macro_export]` inside a `cfg`-gated module cannot be referred to by an
// absolute path from within this crate.
pub mod contract;
pub mod device_auth_store;
pub mod login;
pub mod models;
pub mod oidc;
pub mod oidc_config;
pub mod opaque_token;
pub mod pending_auth_store;
pub mod repository;
pub mod session_name;
pub mod session_store;

#[cfg(test)]
#[path = "sql_shape_tests.rs"]
mod sql_shape_tests;
