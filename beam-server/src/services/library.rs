use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use beam_domain::models::file::LibraryFilePosition;
use sea_orm::DbErr;
use thiserror::Error;
use tracing::{error, warn};
use uuid::Uuid;

use crate::models::{Library, LibraryFile, ScanJob};

/// One page of a library's files, as
/// [`LibraryService::get_library_files`] reads it.
#[derive(Debug, Clone)]
pub struct LibraryFilePage {
    /// The files on the page, by stored path then id.
    pub items: Vec<LibraryFile>,
    /// Whether another page follows.
    pub has_next_page: bool,
}
use beam_index::runtime::LibraryWatchHook;
use beam_index::services::index::{IndexError, IndexService};
use beam_index::services::notification::{EventCategory, NewAdminEvent, NotificationService};
use beam_index::services::scan::{ScanTrigger, StoppedScan};

pub trait PathValidator: Send + Sync + std::fmt::Debug {
    /// Validates a *library root* at registration, returning the canonical
    /// absolute path.
    ///
    /// Named for the root deliberately: the rules below are the ones a root has
    /// to satisfy, not the ones an arbitrary path inside a library does. Beam
    /// never validates the latter -- file references are resolved server-side
    /// from the catalog (NFR-601) -- so nothing here has to hold for a media
    /// file.
    ///
    /// Returns `LibraryError::PathNotFound` if the root does not resolve, or
    /// resolves to something that is not a directory.
    /// Returns `LibraryError::PathOutsideRoot` if the root escapes `root`.
    fn validate_library_root(&self, requested: &Path, root: &Path)
    -> Result<PathBuf, LibraryError>;
}

#[derive(Debug)]
pub struct OsPathValidator;

impl PathValidator for OsPathValidator {
    fn validate_library_root(
        &self,
        requested: &Path,
        root: &Path,
    ) -> Result<PathBuf, LibraryError> {
        // The messages below reach an administrator's browser as the `detail`
        // of a 400, so none of them names a filesystem path (NFR-108). The
        // paths go to the log, which is where the operator who can act on them
        // is looking.
        let canonical_root = root.canonicalize().map_err(|e| {
            error!(root = %root.display(), error = %e, "failed to canonicalize video_dir");
            LibraryError::PathNotFound("Video directory is not accessible".to_string())
        })?;

        let target_path = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            root.join(requested)
        };

        let canonical_target = target_path.canonicalize().map_err(|e| {
            warn!(requested = %target_path.display(), error = %e, "library path does not resolve");
            LibraryError::PathNotFound("Library path does not exist".to_string())
        })?;

        if !canonical_target.starts_with(&canonical_root) {
            warn!(
                requested = %canonical_target.display(),
                root = %canonical_root.display(),
                "library path resolves outside the video directory"
            );
            return Err(LibraryError::PathOutsideRoot(
                "Library path must be within the configured video directory".to_string(),
            ));
        }

        // A scan refuses a root that is not a directory, so accepting one here
        // would register a library that returns 201 and then fails every scan
        // for the rest of its life. Refuse it at the point the operator can
        // still correct the path.
        if !canonical_target.is_dir() {
            warn!(
                requested = %canonical_target.display(),
                "library root is not a directory"
            );
            return Err(LibraryError::PathNotFound(
                "Library root path is not a directory".to_string(),
            ));
        }

        Ok(canonical_target)
    }
}

/// Test doubles. No crate depends on `beam-server`, so they are plain
/// `#[cfg(test)]`: the literal form cargo-mutants recognises and never mutates.
#[cfg(test)]
pub mod in_memory {
    use super::*;

    #[derive(Debug, Clone)]
    pub enum InMemoryPathValidatorResult {
        Success(PathBuf),
        PathNotFound(String),
        PathOutsideRoot(String),
    }

    #[derive(Debug)]
    pub struct InMemoryPathValidator {
        result: InMemoryPathValidatorResult,
    }

    impl InMemoryPathValidator {
        pub fn success(path: PathBuf) -> Self {
            Self {
                result: InMemoryPathValidatorResult::Success(path),
            }
        }

        pub fn path_not_found(msg: impl Into<String>) -> Self {
            Self {
                result: InMemoryPathValidatorResult::PathNotFound(msg.into()),
            }
        }

        pub fn path_outside_root(msg: impl Into<String>) -> Self {
            Self {
                result: InMemoryPathValidatorResult::PathOutsideRoot(msg.into()),
            }
        }
    }

    impl PathValidator for InMemoryPathValidator {
        fn validate_library_root(
            &self,
            _requested: &Path,
            _root: &Path,
        ) -> Result<PathBuf, LibraryError> {
            match &self.result {
                InMemoryPathValidatorResult::Success(path) => Ok(path.clone()),
                InMemoryPathValidatorResult::PathNotFound(msg) => {
                    Err(LibraryError::PathNotFound(msg.clone()))
                }
                InMemoryPathValidatorResult::PathOutsideRoot(msg) => {
                    Err(LibraryError::PathOutsideRoot(msg.clone()))
                }
            }
        }
    }
}

// Re-exported at the module root so the doubles keep the paths they had before
// they moved into `in_memory`.
#[cfg(test)]
pub use in_memory::{InMemoryPathValidator, InMemoryPathValidatorResult};

/// What a candidate library root collides with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootConflict {
    /// The candidate is, contains, or lies inside this existing library root.
    Library(PathBuf),
    /// The candidate is, contains, or lies inside the server's data directory.
    DataDir,
}

/// Whether a candidate library root overlaps an existing library root or the
/// data directory.
///
/// Overlap in either direction is a conflict. A root inside another library
/// indexes the same files twice, as two libraries with two sets of rows and
/// two watches; a root containing another does the same from the other side.
/// A root holding the data directory would index Beam's own artwork cache and
/// have Beam writing under a library root, which FR-202 forbids; a root inside
/// the data directory is Beam's state, not media.
///
/// Every path must already be canonical: `Path::starts_with` compares whole
/// components, so `/m/movies` does not contain `/m/movies2`, but it cannot see
/// through a `..` or a symlink.
pub fn find_root_conflict(
    candidate: &Path,
    existing: &[PathBuf],
    data_dir: &Path,
) -> Option<RootConflict> {
    if roots_overlap(candidate, data_dir) {
        return Some(RootConflict::DataDir);
    }
    existing
        .iter()
        .find(|root| roots_overlap(candidate, root))
        .map(|root| RootConflict::Library(root.clone()))
}

/// Whether one canonical path is, contains, or lies inside the other.
fn roots_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Two registered libraries whose roots overlap. Registration refuses this
/// now, but a library registered before it did may still be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingLibraryOverlap {
    pub first: Uuid,
    pub second: Uuid,
}

/// Why the stored libraries stop the server from starting.
#[derive(Debug, Error)]
pub enum StartupRootError {
    #[error("failed to list libraries to check BEAM_DATA_DIR against them: {0}")]
    Db(#[from] DbErr),
    /// The data directory is, contains, or lies inside a library root. Beam
    /// writes its artwork cache there, and it must never write under a
    /// library (FR-202), so this is fatal rather than a warning.
    #[error(
        "BEAM_DATA_DIR ({data_dir}) overlaps the root of library '{library}' ({root}); \
         Beam never writes inside a library, so move BEAM_DATA_DIR outside every library root \
         and restart"
    )]
    DataDirOverlapsLibrary {
        data_dir: PathBuf,
        library: String,
        root: PathBuf,
    },
}

/// Check the stored library roots against the data directory and each other,
/// once at startup.
///
/// Registration refuses both overlaps, but it cannot see a data directory
/// that is moved *into* an existing library afterwards, nor libraries stored
/// before it refused them. The first is fatal: starting would write the
/// artwork cache under a library root. The second only warns: those
/// installations work today, and refusing to start would take them down over
/// a condition that costs duplicated rows, not correctness. The overlaps are
/// returned so the caller (and a test) can see what was reported.
///
/// `data_dir` must be canonical; stored roots already are.
pub async fn audit_existing_roots(
    library_repo: &dyn beam_domain::repositories::LibraryRepository,
    data_dir: &Path,
) -> Result<Vec<ExistingLibraryOverlap>, StartupRootError> {
    let libraries = library_repo.find_all().await?;
    if let Some(library) = libraries
        .iter()
        .find(|library| roots_overlap(&library.root_path, data_dir))
    {
        return Err(StartupRootError::DataDirOverlapsLibrary {
            data_dir: data_dir.to_path_buf(),
            library: library.name.clone(),
            root: library.root_path.clone(),
        });
    }

    let mut overlaps = Vec::new();
    for (index, first) in libraries.iter().enumerate() {
        for second in &libraries[index + 1..] {
            if roots_overlap(&first.root_path, &second.root_path) {
                warn!(
                    first = %first.id,
                    first_root = %first.root_path.display(),
                    second = %second.id,
                    second_root = %second.root_path.display(),
                    "two libraries overlap; their shared files are indexed twice. \
                     Delete one and register a disjoint root"
                );
                overlaps.push(ExistingLibraryOverlap {
                    first: first.id,
                    second: second.id,
                });
            }
        }
    }
    Ok(overlaps)
}

/// A catalogued file resolved to where it lives on disk.
///
/// Server-internal on purpose: it carries the absolute path the delivery
/// routes open, which NFR-108 keeps out of every client-facing response. It is
/// deliberately neither `Serialize` nor a `Schema`, so it cannot be returned
/// from a handler by accident; the client-facing view of a file is
/// [`LibraryFile`], whose path is relative to the library root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocatedFile {
    pub id: Uuid,
    /// Absolute path of the file on the server's filesystem.
    pub path: PathBuf,
    /// Root of the library the file was indexed under: delivery opens `path`
    /// beneath it, following no link on the way (FR-212).
    pub library_root: PathBuf,
    /// Detected MIME type (e.g. "video/mp4"), if known.
    pub mime_type: Option<String>,
}

impl LocatedFile {
    /// `file`, found in the library rooted at `library_root`.
    fn new(file: beam_domain::models::MediaFile, library_root: PathBuf) -> Self {
        let beam_domain::models::MediaFile {
            id,
            library_id: _,
            path,
            hash: _,
            size_bytes: _,
            mtime: _,
            identity: _,
            mime_type,
            duration: _,
            container_format: _,
            status: _,
            content: _,
            scanned_at: _,
            updated_at: _,
            missing_since: _,
            classifier_version: _,
            container_tags: _,
        } = file;
        LocatedFile {
            id,
            path,
            library_root,
            mime_type,
        }
    }
}

#[async_trait::async_trait]
pub trait LibraryService: Send + Sync + std::fmt::Debug {
    /// Every stored library, each with its file count. Unfiltered: narrowing
    /// the list to what a caller may see is the caller's access policy's job.
    async fn get_libraries(&self) -> Result<Vec<Library>, LibraryError>;

    /// A single library by ID, with its file count: `Ok(None)` when no
    /// library has that ID.
    async fn get_library_by_id(&self, library_id: Uuid) -> Result<Option<Library>, LibraryError>;

    /// One page of a library's files, by stored path then id: at most
    /// `first`, after the file at `after` -- its path relative to the root,
    /// as [`LibraryFile::path`] reports it, and its id -- or from the first.
    async fn get_library_files(
        &self,
        library_id: Uuid,
        after: Option<(String, Uuid)>,
        first: NonZeroU32,
    ) -> Result<LibraryFilePage, LibraryError>;

    /// Get a single file by its ID: `Ok(None)` when no file has it.
    async fn get_file_by_id(&self, file_id: Uuid) -> Result<Option<LocatedFile>, LibraryError>;

    /// Create a new library, watched by the filesystem watcher from the
    /// moment it exists.
    async fn create_library(
        &self,
        name: String,
        root_path: String,
    ) -> Result<Library, LibraryError>;

    /// Make sure the library the configuration declares (`BEAM_LIBRARIES`,
    /// issue #455) is stored, creating it if it is not. Never renames,
    /// moves or deletes a stored library.
    ///
    /// The root is validated exactly as [`Self::create_library`] validates
    /// one. A stored library at the same canonical root is the declared one,
    /// whatever it is called; a stored library holding the name at another
    /// root leaves the declaration unapplied. A created library is neither
    /// scanned nor watched here: it is declared before the background
    /// indexer starts, whose startup pass watches and scans every stored
    /// library.
    async fn declare_library(
        &self,
        name: String,
        root_path: String,
    ) -> Result<LibraryDeclared, LibraryError>;

    /// Start a scan of a library, returning its job as registered: queued.
    /// The scan runs on a task of its own; follow it with
    /// [`Self::get_scan`]. Fails with [`LibraryError::ScanInProgress`] while
    /// a scan of the library is queued or running, and with
    /// [`LibraryError::PathNotFound`] when its root is not a directory.
    async fn start_scan(&self, library_id: Uuid) -> Result<ScanJob, LibraryError>;

    /// The latest scan of a library in this process: `None` when there has
    /// been none since the server started.
    async fn get_scan(&self, library_id: Uuid) -> Result<Option<ScanJob>, LibraryError>;

    /// Delete a library by ID. A scan of it that is queued or running is
    /// cancelled and waited for first, and no new one starts (see
    /// [`IndexService::stop_scan`]); the indexer forgets the library's latest
    /// job after, and the watcher stops watching it.
    ///
    /// `Ok(true)` when the library was deleted; `Ok(false)` when there was no
    /// such library to delete, which the route answers `404`. A missing
    /// library may instead be reported as [`LibraryError::LibraryNotFound`] --
    /// [`LocalLibraryService`] does so, and never returns `false`.
    async fn delete_library(&self, library_id: Uuid) -> Result<bool, LibraryError>;
}

/// What [`LibraryService::declare_library`] found or did.
#[derive(Debug, Clone)]
pub enum LibraryDeclared {
    /// No library was stored at the root, so this one was created.
    Created(Library),
    /// A library is already stored at the root. It is left as it is, under
    /// `stored_name` -- which may differ from the declared name.
    AlreadyStored { stored_name: String },
    /// A library at another root already has the declared name. Nothing was
    /// created, and the stored library was not moved.
    NameTaken,
}

#[derive(Debug)]
pub struct LocalLibraryService {
    library_repo: Arc<dyn beam_domain::repositories::LibraryRepository>,
    file_repo: Arc<dyn beam_domain::repositories::FileRepository>,
    video_dir: PathBuf,
    /// The server's data directory, canonical. No library root may overlap it.
    data_dir: PathBuf,
    notification_service: Arc<dyn NotificationService>,
    index_service: Arc<dyn IndexService>,
    path_validator: Arc<dyn PathValidator>,
    /// Told when a library is created or deleted, so the filesystem watcher
    /// follows at once (issue #180).
    watch_hook: Arc<dyn LibraryWatchHook>,
}

/// What [`LocalLibraryService`] is built from.
#[derive(Debug, Clone)]
pub struct LibraryServiceDependencies {
    pub library_repo: Arc<dyn beam_domain::repositories::LibraryRepository>,
    pub file_repo: Arc<dyn beam_domain::repositories::FileRepository>,
    /// The root every library path must lie beneath.
    pub video_dir: PathBuf,
    /// The server's data directory. Must be canonical: it is compared
    /// component-wise against canonical library roots.
    pub data_dir: PathBuf,
    pub notification_service: Arc<dyn NotificationService>,
    pub index_service: Arc<dyn IndexService>,
    pub path_validator: Arc<dyn PathValidator>,
    /// Told when a library is created or deleted, so the filesystem watcher
    /// follows at once (issue #180).
    pub watch_hook: Arc<dyn LibraryWatchHook>,
}

impl LocalLibraryService {
    pub fn new(dependencies: LibraryServiceDependencies) -> Self {
        let LibraryServiceDependencies {
            library_repo,
            file_repo,
            video_dir,
            data_dir,
            notification_service,
            index_service,
            path_validator,
            watch_hook,
        } = dependencies;
        LocalLibraryService {
            library_repo,
            file_repo,
            video_dir,
            data_dir,
            notification_service,
            index_service,
            path_validator,
            watch_hook,
        }
    }

    /// Store a library at `canonical_target`, a validated root, unless it
    /// overlaps one of the `stored` libraries or the data directory, and
    /// announce it. Neither scans nor watches it.
    async fn store_library(
        &self,
        name: String,
        canonical_target: PathBuf,
        stored: Vec<beam_domain::models::Library>,
    ) -> Result<beam_domain::models::Library, LibraryError> {
        // As with the validator, the rejections name no path (NFR-108); the
        // log does.
        let existing_roots: Vec<PathBuf> = stored
            .into_iter()
            .map(|library| library.root_path)
            .collect();
        match find_root_conflict(&canonical_target, &existing_roots, &self.data_dir) {
            None => {}
            Some(RootConflict::DataDir) => {
                warn!(
                    requested = %canonical_target.display(),
                    data_dir = %self.data_dir.display(),
                    "library path overlaps the data directory"
                );
                return Err(LibraryError::PathOverlapsDataDir);
            }
            Some(RootConflict::Library(existing)) => {
                warn!(
                    requested = %canonical_target.display(),
                    existing = %existing.display(),
                    "library path overlaps an existing library"
                );
                return Err(LibraryError::PathOverlapsLibrary);
            }
        }

        let created = self
            .library_repo
            .create(beam_domain::models::CreateLibrary {
                name,
                root_path: canonical_target,
                description: None,
            })
            .await?;

        self.notification_service.publish(NewAdminEvent::info(
            EventCategory::System,
            format!("Library '{}' created", created.name),
            Some(created.id),
            Some(created.name.clone()),
        ));
        Ok(created)
    }
}

#[async_trait::async_trait]
impl LibraryService for LocalLibraryService {
    async fn get_libraries(&self) -> Result<Vec<Library>, LibraryError> {
        let domain_libraries = self.library_repo.find_all().await?;

        let mut result = Vec::new();
        for lib in domain_libraries {
            let file_count = self.library_repo.count_files(lib.id).await?;
            result.push(Library::from_domain(lib, file_count));
        }

        Ok(result)
    }

    async fn get_library_by_id(&self, lib_uuid: Uuid) -> Result<Option<Library>, LibraryError> {
        let library = self.library_repo.find_by_id(lib_uuid).await?;

        match library {
            Some(lib) => {
                let file_count = self.library_repo.count_files(lib.id).await?;
                Ok(Some(Library::from_domain(lib, file_count)))
            }
            None => Ok(None),
        }
    }

    async fn get_library_files(
        &self,
        lib_uuid: Uuid,
        after: Option<(String, Uuid)>,
        first: NonZeroU32,
    ) -> Result<LibraryFilePage, LibraryError> {
        let library = self
            .library_repo
            .find_by_id(lib_uuid)
            .await?
            .ok_or(LibraryError::LibraryNotFound)?;

        // A cursor carries the path relative to the root, as the page
        // reported it, so the absolute path never leaves the server
        // (NFR-108); it is rebuilt here to seek on.
        let after = after.map(|(relative, id)| LibraryFilePosition {
            path: library.root_path.join(relative),
            id,
        });
        // One row more than the page holds says whether another follows.
        let probe = first.saturating_add(1);
        let mut files = self
            .file_repo
            .find_page_by_library(lib_uuid, after, probe)
            .await?;
        let has_next_page = files.len() > first.get() as usize;
        files.truncate(first.get() as usize);

        // Reported relative to the library's root, never as the absolute path
        // the file is stored under (NFR-108).
        Ok(LibraryFilePage {
            items: files
                .into_iter()
                .map(|file| LibraryFile::from_domain(file, &library.root_path))
                .collect(),
            has_next_page,
        })
    }

    async fn get_file_by_id(&self, file_uuid: Uuid) -> Result<Option<LocatedFile>, LibraryError> {
        let Some(file) = self.file_repo.find_by_id(file_uuid).await? else {
            return Ok(None);
        };
        // A library's files go with it, so its library is always there; were
        // it not, there would be no root to open the file beneath.
        let Some(library) = self.library_repo.find_by_id(file.library_id).await? else {
            return Ok(None);
        };
        Ok(Some(LocatedFile::new(file, library.root_path)))
    }

    async fn create_library(
        &self,
        name: String,
        root_path: String,
    ) -> Result<Library, LibraryError> {
        let canonical_target = self
            .path_validator
            .validate_library_root(Path::new(&root_path), &self.video_dir)?;
        let stored = self.library_repo.find_all().await?;
        let created = self.store_library(name, canonical_target, stored).await?;

        // What the root already holds is indexed by a scan of its own
        // (FR-213), registered now so the job is readable as soon as the
        // request answers. A scan that cannot start -- the root gone since it
        // was validated, or the library already being scanned -- does not
        // undo the creation: it is logged, and the periodic rescan or an
        // administrator's indexes the library instead.
        let library_id = created.id;
        let ticket = match self
            .index_service
            .begin_scan(library_id, ScanTrigger::Created)
            .await
        {
            Ok(ticket) => Some(ticket),
            Err(e) => {
                warn!(%library_id, error = %e, "could not start the new library's first scan");
                None
            }
        };

        // Watched from now, not from the next maintenance cycle -- but on a
        // task of its own: registering walks the library's tree (a native
        // watch per directory, or a poller's first snapshot of a network
        // share), which can take minutes the request should not wait for.
        // A failure is logged by the hook, and the cycle registers the
        // library instead; a library deleted before its registration lands
        // is unwatched by that cycle too.
        //
        // The first scan runs once the watch is registered, as the startup
        // scan follows every registration: a file written while the scan
        // walks is then reported by the watch rather than missed until the
        // periodic rescan. Until then the job reads as queued. A task that
        // dies unfinished fails the job as interrupted.
        let watch_hook = self.watch_hook.clone();
        let index_service = self.index_service.clone();
        let watched = created.clone();
        tokio::spawn(async move {
            watch_hook.library_created(&watched).await;
            if let Some(ticket) = ticket
                && let Err(e) = index_service.run_scan(ticket).await
            {
                warn!(%library_id, error = %e, "new library's first scan failed");
            }
        });

        // Nothing is indexed until its first scan has run.
        Ok(Library::from_domain(created, 0))
    }

    async fn declare_library(
        &self,
        name: String,
        root_path: String,
    ) -> Result<LibraryDeclared, LibraryError> {
        let canonical_target = self
            .path_validator
            .validate_library_root(Path::new(&root_path), &self.video_dir)?;
        let stored = self.library_repo.find_all().await?;
        // The root is the identity: it is what the deployment mounts, and an
        // administrator may have created the library under another name.
        if let Some(existing) = stored
            .iter()
            .find(|library| library.root_path == canonical_target)
        {
            return Ok(LibraryDeclared::AlreadyStored {
                stored_name: existing.name.clone(),
            });
        }
        if stored.iter().any(|library| library.name == name) {
            return Ok(LibraryDeclared::NameTaken);
        }
        let created = self.store_library(name, canonical_target, stored).await?;
        Ok(LibraryDeclared::Created(Library::from_domain(created, 0)))
    }

    async fn start_scan(&self, library_id: Uuid) -> Result<ScanJob, LibraryError> {
        let ticket = self
            .index_service
            .begin_scan(library_id, ScanTrigger::Manual)
            .await?;
        let job = ticket.job();
        // The request answers now; the scan runs as long as it runs. A task
        // that dies unfinished fails the job as interrupted.
        let index_service = self.index_service.clone();
        tokio::spawn(async move {
            if let Err(e) = index_service.run_scan(ticket).await {
                warn!(library_id = %library_id, error = %e, "library scan failed");
            }
        });
        Ok(ScanJob::from(job))
    }

    async fn get_scan(&self, library_id: Uuid) -> Result<Option<ScanJob>, LibraryError> {
        self.library_repo
            .find_by_id(library_id)
            .await?
            .ok_or(LibraryError::LibraryNotFound)?;
        Ok(self.index_service.scan_job(library_id).map(ScanJob::from))
    }

    async fn delete_library(&self, lib_uuid: Uuid) -> Result<bool, LibraryError> {
        let library = self
            .library_repo
            .find_by_id(lib_uuid)
            .await?
            .ok_or(LibraryError::LibraryNotFound)?;

        // A scan stops after the file it is on and fails as cancelled. It is
        // waited for, so it never writes files or titles for a library whose
        // rows are going -- which would leave orphaned titles and fail the
        // job as an internal error. A scan held on one file past the timeout
        // does not hold the delete: whatever it then writes is refused with
        // the library, or left for the orphan sweep.
        //
        // The library stays retired -- nothing scans or reconciles it -- only
        // once the delete has succeeded. A delete that fails returns early
        // and drops the retirement, so the library, still stored and listed,
        // is scanned and watched again.
        let StoppedScan {
            in_time,
            retirement,
        } = self.index_service.stop_scan(lib_uuid).await;
        if !in_time {
            warn!(
                library_id = %lib_uuid,
                "a scan of the library did not stop in time; deleting the library anyway"
            );
        }
        self.library_repo.delete(lib_uuid).await?;
        retirement.commit();
        self.index_service.forget_library(lib_uuid);
        self.watch_hook.library_deleted(lib_uuid).await;

        self.notification_service.publish(NewAdminEvent::info(
            EventCategory::System,
            format!("Library '{}' deleted", library.name),
            Some(lib_uuid),
            Some(library.name),
        ));

        Ok(true)
    }
}

#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("Database error: {0}")]
    Db(#[from] DbErr),
    #[error("Library not found")]
    LibraryNotFound,
    #[error("Path not found: {0}")]
    PathNotFound(String),
    #[error("Library path is outside the permitted root: {0}")]
    PathOutsideRoot(String),
    // Unit variants: the message is the whole story, and names no path
    // (NFR-108).
    #[error("Library path is, contains, or lies inside an existing library")]
    PathOverlapsLibrary,
    #[error("Library path overlaps the server's data directory")]
    PathOverlapsDataDir,
    #[error("A scan of this library is already queued or running")]
    ScanInProgress,
}

impl From<IndexError> for LibraryError {
    fn from(e: IndexError) -> Self {
        match e {
            IndexError::Db(db_err) => LibraryError::Db(db_err),
            IndexError::LibraryNotFound => LibraryError::LibraryNotFound,
            IndexError::PathNotFound(s) => LibraryError::PathNotFound(s),
            IndexError::ScanInProgress => LibraryError::ScanInProgress,
            // Unreachable: a cancelled scan is reported through its job, and
            // a panic is contained per file, never by the call that starts
            // the scan. An internal error rather than a plausible 4xx if
            // that ever changes.
            IndexError::Cancelled | IndexError::Panicked => {
                LibraryError::Db(DbErr::Custom(e.to_string()))
            }
        }
    }
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod library_tests;

#[cfg(test)]
#[path = "library_roots_tests.rs"]
mod library_roots_tests;
