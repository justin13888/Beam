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
