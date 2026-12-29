//! Refuses a database password Beam's own examples have published.
//!
//! Releases before 0.2.0 shipped a Compose file whose database password was
//! `password` unless an operator changed it, so an installation can still have
//! one anybody can look up. The server will not start on it, whatever else is
//! configured: the message says how to change it without losing the database.

use sea_orm::sqlx::ConnectOptions;
use sea_orm::sqlx::postgres::PgConnectOptions;

/// Every password an example of Beam's has held, for the database or for
/// anything else: what is copied from one place is pasted in another.
const PUBLISHED: &[&str] = &[
    "password",
    "change_me",
    "beam-dev-secret",
    "<password>",
    "NEW_PASSWORD",
];

/// Whether `options` signs in with a published password, wherever the driver
/// took it from: the URL, or `PGPASSWORD`.
fn is_published(options: &PgConnectOptions) -> bool {
    // The driver shows a password only as part of a URL, so compare two.
    let shown = |options: &PgConnectOptions| options.to_url_lossy().password().map(str::to_owned);
    let actual = shown(options);
    PUBLISHED
        .iter()
        .any(|published| actual == shown(&options.clone().password(published)))
}

/// What is wrong with the database at `url`, if anything is.
pub(crate) fn check(url: &str) -> Result<(), String> {
    // The driver's own error may quote the URL, and with it the password.
    let options: PgConnectOptions = url
        .parse()
        .map_err(|_| "is not a postgres:// connection URL".to_owned())?;
    if !is_published(&options) {
        return Ok(());
    }
    let user = options.get_username();
    Err(format!(
        "the database password is one Beam's own examples published, so anybody can look it up. \
         Beam does not start until it is changed. The data is kept:\n\
         \n\
         1. Make a new password:  openssl rand -hex 24\n\
         2. Start the database alone and give it that password. With the Compose files:\n\
         \n\
         \x20     docker compose up -d postgres\n\
         \x20     docker compose exec postgres psql -U {user} -d postgres \\\n\
         \x20       -c \"ALTER ROLE \\\"{user}\\\" WITH PASSWORD 'the new password'\"\n\
         \n\
         3. Set POSTGRES_PASSWORD to it in .env. Where BEAM_DATABASE_URL is set, change it there\n\
         \x20  too, or remove it to use the Compose file's own database.\n\
         4. Start Beam again:  docker compose up -d\n\
         \n\
         With podman, write podman for docker. For a database of your own, run the ALTER ROLE\n\
         statement on it and change BEAM_DATABASE_URL."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_published_password_is_refused_wherever_it_is_written() {
        for url in [
            "postgres://beam:password@db:5432/beam",
            "postgresql://beam:password@db/beam?sslmode=require",
            "postgres://beam:p%61ssword@db/beam",
            "postgres://beam@db/beam?password=password",
            "postgres://beam:mine@db/beam?password=password",
            "postgres://beam:change_me@db/beam",
        ] {
            let error = check(url).expect_err(url);
            assert!(error.contains("ALTER ROLE \\\"beam\\\""), "{url}: {error}");
        }
        // As the driver holds one it read from PGPASSWORD.
        assert!(is_published(&PgConnectOptions::new().password("password")));
    }

    #[test]
    fn any_other_password_is_accepted() {
        for url in [
            "postgres://beam:password1@db/beam",
            "postgres://beam:Password@db/beam",
            "postgres://password:mine@password/password",
        ] {
            assert_eq!(check(url), Ok(()), "{url}");
        }
    }

    #[test]
    fn an_unusable_url_is_named_without_being_quoted() {
        let error = check("postgres://beam:s3cret@db:port/beam").expect_err("no such port");
        assert!(!error.contains("s3cret"), "{error}");
    }

    /// Every file under `path` an operator might copy a setting from.
    fn examples(path: &Path, found: &mut Vec<PathBuf>) {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                examples(&entry.unwrap().path(), found);
            }
        } else if path.to_str().is_some_and(|p| {
            [".example", ".md", ".mdx", ".yaml"]
                .iter()
                .any(|e| p.ends_with(e))
        }) {
            found.push(path.to_owned());
        }
    }

    /// The database passwords `text` spells out: in a URL, or after the name of
    /// a variable that holds one. A `$` means it is taken from elsewhere.
    fn passwords(text: &str) -> Vec<&str> {
        let urls = text.split("postgres://").chain(text.split("postgresql://"));
        let in_urls = urls.skip(1).filter_map(|rest| {
            let authority = rest.split(|c: char| c == '/' || c.is_whitespace()).next()?;
            // What follows the last interpolation, if there is one.
            let user = authority.rsplit_once('@')?.0.rsplit('}').next()?;
            Some(user.split_once(':')?.1)
        });
        let assigned = ["POSTGRES_PASSWORD=", "PGPASSWORD="]
            .into_iter()
            .flat_map(|name| text.split(name).skip(1))
            .filter_map(|rest| rest.split(|c: char| c.is_whitespace() || c == '`').next());
        in_urls
            .chain(assigned)
            .map(|password| password.trim_matches(['\'', '"']))
            .filter(|password| !password.is_empty() && !password.contains('$'))
            .collect()
    }

    /// Whatever password an example spells out, the server refuses, so an
    /// example that gains a new one fails here until it is listed.
    #[test]
    fn every_password_the_examples_spell_out_is_refused() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut files = Vec::new();
        for name in [
            ".env.example",
            "README.md",
            "compose.yaml",
            "compose.beam.yaml",
            "compose.dependencies.yaml",
            "compose.release.yaml",
            "beam-server/.env.example",
            "beam-server/README.md",
            "beam-migration/README.md",
            "beam-docs/src/content/docs",
            "charts",
            "docs",
        ] {
            examples(&root.join(name), &mut files);
        }

        let mut spelled = 0;
        for file in files {
            for password in passwords(&std::fs::read_to_string(&file).unwrap()) {
                spelled += 1;
                assert!(
                    PUBLISHED.contains(&password),
                    "{} publishes the password {password:?}",
                    file.display()
                );
            }
        }
        assert!(spelled > 0, "no example was read");
    }
}
