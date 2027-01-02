//! What stops the server before it has anything to serve, asked of the real
//! binary: nothing here reaches a database.

use std::process::{Command, Stdio};

/// Start the server with `env` and nothing else, and return what it said as it
/// gave up.
fn refusal(env: &[(&str, &str)]) -> String {
    let dir = tempfile::tempdir().expect("a directory");
    let mut command = Command::new(env!("CARGO_BIN_EXE_beam-server"));
    command
        .env_clear()
        // A server linked to a system FFmpeg needs it to load at all.
        .envs(std::env::var_os("LD_LIBRARY_PATH").map(|path| ("LD_LIBRARY_PATH", path)))
        .env("BEAM_VIDEO_DIR", dir.path())
        .env("BEAM_DATA_DIR", dir.path())
        .envs(env.iter().copied())
        .current_dir(dir.path())
        .stdin(Stdio::null());
    let output = command.output().expect("run beam-server");
    assert!(!output.status.success(), "the server started: {output:?}");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_published_database_password_stops_the_server_and_says_how_to_change_it() {
    // Port 1: a server that got as far as connecting would say so instead.
    for env in [
        [(
            "BEAM_DATABASE_URL",
            "postgres://beam:password@127.0.0.1:1/beam",
        )]
        .as_slice(),
        &[
            ("BEAM_DATABASE_URL", "postgres://beam@127.0.0.1:1/beam"),
            ("PGPASSWORD", "password"),
        ],
    ] {
        let said = refusal(env);
        assert!(said.contains("BEAM_DATABASE_URL"), "{said}");
        assert!(said.contains("ALTER ROLE"), "{said}");
    }
}

/// Half a link would look connected and do nothing, so it stops the server,
/// which names what is missing.
#[test]
fn an_incomplete_stacks_link_stops_the_server_by_name() {
    let said = refusal(&[("BEAM_STACKS_URL", "https://stacks.example.com")]);
    assert!(said.contains("BEAM_STACKS_LINK_KEY"), "{said}");
    assert!(said.contains("BEAM_STACKS_FINGERPRINT"), "{said}");
}

/// The key comes before the configuration it goes into.
#[test]
fn a_link_key_is_made_before_anything_is_configured() {
    let dir = tempfile::tempdir().expect("a directory");
    let output = Command::new(env!("CARGO_BIN_EXE_beam-server"))
        .env_clear()
        .envs(std::env::var_os("LD_LIBRARY_PATH").map(|path| ("LD_LIBRARY_PATH", path)))
        .current_dir(dir.path())
        .arg("generate-link-key")
        .output()
        .expect("run beam-server");
    assert!(output.status.success(), "{output:?}");
    let said = String::from_utf8(output.stdout).expect("text");
    let secret = said
        .split_whitespace()
        .find(|word| word.starts_with("stacks-link-sk1_"))
        .expect("a secret");
    let key = stacks_link::SecretKey::from_encoded(secret).expect("a usable secret");
    assert!(said.contains(&key.fingerprint().to_string()), "{said}");
}
