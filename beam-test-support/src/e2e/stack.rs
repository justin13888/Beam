//! One composed stack per test: a database of its own, a library of its own,
//! and a `beam-server` process over both, signed in to through Dex.
//!
//! Or, in the tier's **deployed mode**, a library of its own beside a server
//! the suite did not start. With [`SERVER_URL_ENV`] set, a test drives the
//! server a deployment runs -- `mise run k8s:smoke` points it at the Helm
//! chart installed into a throwaway k3d cluster, through the cluster's
//! ingress -- instead of spawning the binary it was built with:
//!
//! * [`LIBRARY_DIR_ENV`] is a directory on the suite's host that the deployed
//!   server also sees, mounted read-only as the chart library
//!   [`LIBRARY_ENV`] names (`/videos/<name>` in the pod). Each test's tree is
//!   a directory of its own inside it, and [`Stack::library_root`] turns a
//!   path under that tree into the root the server resolves.
//! * The chart declares that library (`BEAM_LIBRARIES`), so the server
//!   creates it at boot -- and every test's library would be inside it,
//!   which the server refuses as an overlap. The first test of a process
//!   therefore deletes it, as an administrator, before anything else.
//! * The server, its database and its settings are the deployment's: one of
//!   each, shared by every test, and none of them the suite's to change. So a
//!   test that sets the server's environment, restarts it, swaps its
//!   database, reads its log or data directory, or queries its database
//!   panics saying so, rather than passing without having tested anything.
//!   Only tests that need none of that -- and whose assertions hold on a
//!   server earlier tests have used -- run this way; `scripts/k8s-smoke.sh`
//!   names them.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use reqwest::Url;
use sea_orm::DatabaseConnection;
use tempfile::TempDir;

use super::client::{self, api};
use super::database::{self, EphemeralDatabase};
use super::idp::{self, Account, Browser};
use super::library::FixtureLibrary;
use super::server::{self, DeployedServer, ServerProcess};
use super::wait;

/// Environment variable naming a deployed server's public URL. Set, it puts
/// the tier in deployed mode (see the module documentation).
pub const SERVER_URL_ENV: &str = "BEAM_E2E_SERVER_URL";

/// Environment variable naming the host directory a deployed server sees as
/// the library [`LIBRARY_ENV`] names. Required in deployed mode.
pub const LIBRARY_DIR_ENV: &str = "BEAM_E2E_LIBRARY_DIR";

/// Environment variable naming the chart library mounted over
/// [`LIBRARY_DIR_ENV`]: the directory under the server's video directory, and
/// the library the deployment declares there. Required in deployed mode.
pub const LIBRARY_ENV: &str = "BEAM_E2E_LIBRARY";

/// How long a device sign-in may take once approved.
const DEVICE_SIGN_IN_BOUND: Duration = Duration::from_secs(60);

/// How long the composed Postgres and Dex have to come up. Generous: a
/// container runtime that has just started them may still be initialising
/// the database.
const DEPENDENCY_BOUND: Duration = Duration::from_secs(120);

/// What a test changes about the stack it starts.
#[derive(Debug, Default, Clone)]
pub struct StackOptions {
    port: Option<u16>,
    env: Vec<(String, String)>,
}

impl StackOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Listen on exactly `port`. Only the browser sign-in needs this: Dex's
    /// static client registers one redirect URI,
    /// `http://localhost:8000/v1/auth/callback`. Every other test takes a
    /// free port. In deployed mode the server's URL must already be on it.
    pub fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    /// Set a server environment variable, over the suite's default for it.
    /// Refused in deployed mode, where the settings are the deployment's.
    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.env.push((name.to_owned(), value.to_owned()));
        self
    }
}

/// A running stack.
#[derive(Debug)]
pub struct Stack {
    /// The tree the server is pointed at. Change it only through this.
    pub library: FixtureLibrary,
    browser: Browser,
    target: Target,
}

/// The server a stack drives.
#[derive(Debug)]
enum Target {
    /// One the suite started, over a database of its own.
    Spawned(Spawned),
    /// One a deployment runs (deployed mode).
    Deployed(Deployed),
}

#[derive(Debug)]
struct Spawned {
    database: EphemeralDatabase,
    db: DatabaseConnection,
    server: ServerProcess,
    /// What [`Stack::restart`] starts again: the binary, its port and its
    /// whole environment.
    binary: PathBuf,
    port: u16,
    settings: Vec<(String, String)>,
    /// Holds the server's `BEAM_DATA_DIR` and its log.
    work: TempDir,
}

#[derive(Debug)]
struct Deployed {
    server: DeployedServer,
    /// The stack's `video_dir` as the server resolves it: relative to its
    /// own video directory.
    root: String,
}

/// Where deployed mode finds its server and the library directory it shares
/// with it, read from the environment.
#[derive(Debug)]
struct Deployment {
    url: String,
    library_dir: PathBuf,
    library: String,
}

impl Deployment {
    /// The deployment [`SERVER_URL_ENV`] names, or `None` when it is unset
    /// and the suite starts its own servers.
    fn from_env() -> Option<Self> {
        let url = std::env::var(SERVER_URL_ENV).ok()?;
        let required = |name: &str| {
            std::env::var(name).unwrap_or_else(|_| {
                panic!(
                    "{SERVER_URL_ENV} points the tier at a deployed server, which also needs \
                     {name}; `mise run k8s:smoke` sets all three"
                )
            })
        };
        Some(Self {
            url,
            library_dir: PathBuf::from(required(LIBRARY_DIR_ENV)),
            library: required(LIBRARY_ENV),
        })
    }
}

impl Stack {
    /// Start `binary` -- the `beam-server` the calling test was built with --
    /// over a new database and an empty library. In deployed mode, attach to
    /// the deployed server instead, with an empty library of the test's own.
    pub async fn start(binary: &Path, options: StackOptions) -> Self {
        match Deployment::from_env() {
            Some(deployment) => Self::attach(deployment, options).await,
            None => Self::spawn(binary, options).await,
        }
    }

    async fn spawn(binary: &Path, options: StackOptions) -> Self {
        let StackOptions { port, env } = options;
        dependencies_ready_once();
        let library = FixtureLibrary::new();
        let database = EphemeralDatabase::create().await;
        let work = tempfile::Builder::new()
            .prefix("beam-e2e-server-")
            .tempdir()
            .expect("create the server's work directory");
        let data_dir = work.path().join("data");
        let port = port.unwrap_or_else(server::free_port);

        let mut settings = default_env(port, &library.video_dir(), &data_dir, database.url());
        settings.extend(env);
        let server = ServerProcess::start(binary, port, &settings, work.path()).await;
        let db = database.connect().await;

        Self {
            library,
            browser: Browser::new(),
            target: Target::Spawned(Spawned {
                database,
                db,
                server,
                binary: binary.to_path_buf(),
                port,
                settings,
                work,
            }),
        }
    }

    async fn attach(deployment: Deployment, options: StackOptions) -> Self {
        let StackOptions { port, env } = options;
        if !env.is_empty() {
            let names: Vec<&str> = env.iter().map(|(name, _)| name.as_str()).collect();
            panic!(
                "{}",
                needs_spawned(&format!("setting {}", names.join(", ")))
            );
        }
        let Deployment {
            url,
            library_dir,
            library: declared,
        } = deployment;
        let server = DeployedServer::attach(&url).await;
        if let Some(port) = port {
            let actual = Url::parse(server.base_url())
                .ok()
                .and_then(|url| url.port_or_known_default());
            assert_eq!(
                actual,
                Some(port),
                "this test needs the server on port {port}, and {SERVER_URL_ENV} ({}) is not",
                server.base_url()
            );
        }
        deployment_ready_once(server.base_url(), &declared);

        let library = FixtureLibrary::new_in(&library_dir);
        let video_dir = library.video_dir();
        let inside = video_dir
            .strip_prefix(&library_dir)
            .expect("the tree is made inside the shared directory");
        let root = Path::new(&declared)
            .join(inside)
            .to_str()
            .expect("a UTF-8 library path")
            .to_owned();
        Self {
            library,
            browser: Browser::new(),
            target: Target::Deployed(Deployed { server, root }),
        }
    }

    /// The root to create a library over `rel` -- a path under the tree's
    /// `video_dir` -- with: relative to the server's video directory, which in
    /// deployed mode is not the tree's.
    pub fn library_root(&self, rel: &str) -> String {
        match &self.target {
            Target::Spawned(_) => rel.to_owned(),
            Target::Deployed(Deployed { server: _, root }) => Path::new(root)
                .join(rel)
                .to_str()
                .expect("a UTF-8 library path")
                .to_owned(),
        }
    }

    fn spawned(&self, what: &str) -> &Spawned {
        match &self.target {
            Target::Spawned(spawned) => spawned,
            Target::Deployed(_) => panic!("{}", needs_spawned(what)),
        }
    }

    fn spawned_mut(&mut self, what: &str) -> &mut Spawned {
        match &mut self.target {
            Target::Spawned(spawned) => spawned,
            Target::Deployed(_) => panic!("{}", needs_spawned(what)),
        }
    }

    /// Stop the server and start it again over the same database, library
    /// and data directory, on the same port and with the same environment:
    /// what an operator's restart does. Sessions survive it, because they are
    /// rows in the database.
    ///
    /// For what only happens as the process starts -- the background workers'
    /// first pass, the artwork cache's index rebuilt from its files. The new
    /// process writes a fresh log over the old one's.
    pub async fn restart(&mut self) {
        let Spawned {
            database: _,
            db: _,
            server,
            binary,
            port,
            settings,
            work,
        } = self.spawned_mut("restarting the server");
        server.stop();
        *server = ServerProcess::start(binary, *port, settings, work.path()).await;
    }

    /// Stop the server and start it again over `database` -- the same
    /// library, data directory, port and every other setting -- and return the
    /// database it ran on until now: what an operator does after restoring a
    /// backup into a new database. The test's own connection
    /// ([`Self::db`]) follows the server to `database`, and [`Self::finish`]
    /// drops `database`; dropping the returned one is the caller's.
    pub async fn restart_on(&mut self, database: EphemeralDatabase) -> EphemeralDatabase {
        let Spawned {
            database: current,
            db,
            server,
            binary,
            port,
            settings,
            work,
        } = self.spawned_mut("moving the server to another database");
        server.stop();
        for (name, value) in settings.iter_mut() {
            if name == "BEAM_DATABASE_URL" {
                database.url().clone_into(value);
            }
        }
        *db = database.connect().await;
        let previous = std::mem::replace(current, database);
        *server = ServerProcess::start(binary, *port, settings, work.path()).await;
        previous
    }

    /// The database the server is running on.
    pub fn database(&self) -> &EphemeralDatabase {
        &self.spawned("naming the server's database").database
    }

    /// The server's `BEAM_DATA_DIR`, as it was started with it.
    pub fn data_dir(&self) -> PathBuf {
        self.spawned("reading the server's data directory")
            .settings
            .iter()
            .rev()
            .find(|(name, _)| name == "BEAM_DATA_DIR")
            .map(|(_, value)| PathBuf::from(value))
            .expect("the suite always sets BEAM_DATA_DIR")
    }

    /// Where the server is reached.
    pub fn base_url(&self) -> &str {
        match &self.target {
            Target::Spawned(spawned) => spawned.server.base_url(),
            Target::Deployed(deployed) => deployed.server.base_url(),
        }
    }

    /// Everything the server process has logged since it last started.
    pub fn server_log(&self) -> String {
        self.spawned("reading the server's log").server.log()
    }

    /// The test's own connection to the server's database.
    pub fn db(&self) -> &DatabaseConnection {
        &self.spawned("querying the server's database").db
    }

    /// The person at the browser.
    pub fn browser(&self) -> &Browser {
        &self.browser
    }

    /// A client presenting no session.
    pub fn anonymous(&self) -> api::Client {
        client::anonymous(self.base_url())
    }

    /// A client presenting `session`.
    pub fn client(&self, session: &str) -> api::Client {
        client::signed_in(self.base_url(), session)
    }

    /// Sign in as `account` through the device grant, the way the Android
    /// app does, and return the session.
    pub async fn sign_in(&self, account: Account) -> String {
        device_sign_in(self.base_url(), &self.browser, account).await
    }

    /// Sign in as `account` through the browser flow and return the session.
    pub async fn sign_in_with_browser(&self, account: Account) -> String {
        self.browser.sign_in(self.base_url(), account).await
    }

    /// End the test: assert the library tree is exactly as the test left it,
    /// stop the server, and drop the database. A deployed server and its
    /// database are left as they are.
    pub async fn finish(self) {
        let Self {
            library,
            browser: _,
            target,
        } = self;
        library.assert_untouched();
        match target {
            Target::Spawned(Spawned {
                database,
                db,
                server,
                binary: _,
                port: _,
                settings: _,
                work,
            }) => {
                drop(server);
                drop(db);
                database.drop_database().await;
                drop(work);
            }
            Target::Deployed(Deployed { server: _, root: _ }) => {}
        }
    }
}

/// Why deployed mode refuses `what`.
fn needs_spawned(what: &str) -> String {
    format!(
        "{what} needs a beam-server the suite starts itself, and {SERVER_URL_ENV} points the \
         tier at a deployed one, whose settings, lifetime and database are not the suite's: run \
         this test through `mise run e2e:server`"
    )
}

/// Sign in to the server at `base_url` as `account` through the device grant,
/// the way the Android app does, approving at Dex as `browser`; return the
/// session.
async fn device_sign_in(base_url: &str, browser: &Browser, account: Account) -> String {
    let anonymous = client::anonymous(base_url);
    let started = anonymous
        .start_device_login()
        .await
        .expect("start a device sign-in")
        .into_inner();
    let approve_at = started
        .verification_uri_complete
        .as_deref()
        .expect("Dex offers a complete verification URI");
    browser.approve_device(approve_at, account).await;

    let poll = api::types::DeviceLoginPoll {
        device_handle: started.device_handle.clone(),
    };
    wait::until(
        "the approved device sign-in to complete",
        DEVICE_SIGN_IN_BOUND,
        || {
            let request = anonymous.poll_device_login(&poll);
            async move {
                match request.await.map(|response| response.into_inner()) {
                    Ok(api::PollDeviceLoginResponse::Status200(complete)) => {
                        Ok(complete.session_token)
                    }
                    Ok(api::PollDeviceLoginResponse::Status202(pending)) => {
                        // The server's interval, which a client must honour.
                        let interval = u64::try_from(pending.interval_secs).unwrap_or(5);
                        tokio::time::sleep(Duration::from_secs(interval)).await;
                        Err(format!("{:?}", pending.status))
                    }
                    Err(error) => panic!("polling the device sign-in failed: {error:?}"),
                }
            }
        },
    )
    .await
}

/// Ready a deployed server for the tier, the first time this is called in
/// the process: wait until Dex serves its discovery document, then sign in as
/// the administrator and delete the library the deployment declares over the
/// shared directory, `declared` -- every test's library is inside it, and the
/// server refuses a root that overlaps another. A server that starts over a
/// database holding no library inside the shared directory creates it again,
/// so each process deletes it once, if it is there. Once earlier tests have
/// stored libraries inside it, a restarted server's re-declaration -- the
/// upgraded pod's in `k8s:smoke` -- is refused as an overlap and logged at
/// error level by `bootstrap::declare_libraries` ("Declared library ... was
/// not created"). That line in the smoke's printed server log is expected,
/// not the failure: the boot goes on and there is nothing to delete.
///
/// On a thread and runtime of its own, for the reason `database::sweep_once`
/// gives.
fn deployment_ready_once(base_url: &str, declared: &str) {
    static READY: OnceLock<bool> = OnceLock::new();
    let base_url = base_url.to_owned();
    let declared = declared.to_owned();
    let ready = READY.get_or_init(|| {
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build the readiness runtime")
                .block_on(async {
                    wait::until(
                        "Dex to serve its discovery document",
                        DEPENDENCY_BOUND,
                        idp::probe,
                    )
                    .await;
                    let session = device_sign_in(&base_url, &Browser::new(), idp::ADMIN).await;
                    let admin = client::signed_in(&base_url, &session);
                    let libraries = admin
                        .list_libraries()
                        .await
                        .expect("list the deployed server's libraries")
                        .into_inner()
                        .items;
                    for library in libraries.iter().filter(|library| library.name == declared) {
                        admin.delete_library(library.id).await.unwrap_or_else(|e| {
                            panic!("delete the library the deployment declares, {declared}: {e:?}")
                        });
                    }
                });
        })
        .join()
        .is_ok()
    });
    assert!(
        *ready,
        "the deployed server could not be readied for the tier; the first failure says why"
    );
}

/// Wait, the first time this is called in the process, until Postgres accepts
/// a connection and Dex serves its discovery document.
///
/// Not every compose provider waits for a service's health check (podman
/// compose's `up --wait` returns at once), and on a `beam-server` that starts
/// before Dex answers, sign-in is off until a discovery retry succeeds, so the
/// suite asks both services itself rather than trusting whoever started them.
/// On a thread and runtime of its own, for the reason `database::sweep_once`
/// gives.
fn dependencies_ready_once() {
    static READY: OnceLock<bool> = OnceLock::new();
    let ready = READY.get_or_init(|| {
        std::thread::spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("build the readiness runtime")
                .block_on(async {
                    wait::until(
                        "Postgres to accept connections",
                        DEPENDENCY_BOUND,
                        database::probe,
                    )
                    .await;
                    wait::until(
                        "Dex to serve its discovery document",
                        DEPENDENCY_BOUND,
                        idp::probe,
                    )
                    .await;
                });
        })
        .join()
        .is_ok()
    });
    assert!(
        *ready,
        "the tier's Postgres and Dex did not come up; the first failure says which"
    );
}

/// The server's configuration in this tier, before a test's own options.
///
/// The OIDC wiring is `mise run dev:up`'s against `dex/config.yaml`; the rest
/// makes the server deterministic to observe: no settle window, no periodic
/// rescan, no watcher unless a test turns it on, and no metadata provider --
/// enrichment would otherwise reach the internet and rename fixture titles
/// to whatever a provider matched.
fn default_env(
    port: u16,
    video_dir: &Path,
    data_dir: &Path,
    database_url: &str,
) -> Vec<(String, String)> {
    let path = |p: &Path| -> String { p.to_str().expect("a UTF-8 path").to_owned() };
    let url = format!("http://localhost:{port}");
    [
        ("BEAM_BIND_ADDRESS", format!("127.0.0.1:{port}")),
        ("BEAM_SERVER_URL", url.clone()),
        ("BEAM_WEB_URL", url),
        ("BEAM_VIDEO_DIR", path(video_dir)),
        ("BEAM_DATA_DIR", path(data_dir)),
        ("BEAM_DATABASE_URL", database_url.to_owned()),
        ("BEAM_DB_MIN_CONNECTIONS", "1".to_owned()),
        ("BEAM_DB_MAX_CONNECTIONS", "5".to_owned()),
        ("BEAM_OIDC_ISSUER", idp::issuer()),
        ("BEAM_OIDC_CLIENT_ID", idp::CLIENT_ID.to_owned()),
        ("BEAM_OIDC_CLIENT_SECRET", idp::CLIENT_SECRET.to_owned()),
        (
            "BEAM_OIDC_CLIENT_AUTH_METHOD",
            "client_secret_post".to_owned(),
        ),
        ("BEAM_OIDC_SCOPES", "openid profile email groups".to_owned()),
        ("BEAM_OIDC_ADMIN_CLAIM", "groups".to_owned()),
        ("BEAM_OIDC_ADMIN_VALUE", "beam-admin".to_owned()),
        ("BEAM_SCAN_SETTLE_SECS", "0".to_owned()),
        ("BEAM_SCAN_INTERVAL_SECS", "86400".to_owned()),
        ("BEAM_WATCH_ENABLED", "false".to_owned()),
        ("BEAM_ENRICH_INTERVAL_SECS", "86400".to_owned()),
        ("BEAM_ANILIST_ENABLED", "false".to_owned()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

/// The path of the workspace a test crate at `manifest_dir` belongs to.
pub fn workspace_root(manifest_dir: &str) -> PathBuf {
    Path::new(manifest_dir)
        .parent()
        .expect("a crate inside the workspace")
        .to_path_buf()
}
