use std::num::NonZeroU32;
use std::path::Path;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::DbErr;
use uuid::Uuid;

use crate::models::file::{
    CreateMediaFile, FileClassification, FileRelink, LibraryFilePosition, MediaFile, QueuedFile,
    UpdateMediaFile,
};

/// Persistence for indexed media files.
///
/// A file the indexer can no longer find is *soft-deleted* (issue #179): its
/// row keeps its id and gains a `missing_since` stamp. Reads therefore come in
/// two kinds, and every method below says which it is.
///
/// * **Visible reads** answer "what can a user browse, open or stream?" and
///   never return a missing row. Everything outside the indexer uses these.
/// * **Reconcile reads** answer "what has the indexer ever recorded here?" and
///   include missing rows, so a path that comes back is restored under its old
///   id instead of being indexed as a new file.
///
/// [`FileRepository::purge_missing`] is the only way a row is ever removed,
/// and only a row that is already missing can be removed by it.
#[cfg_attr(any(test, feature = "test-utils"), mockall::automock)]
#[async_trait]
pub trait FileRepository: Send + Sync + std::fmt::Debug {
    /// Visible read: `None` for a missing file.
    async fn find_by_id(&self, id: Uuid) -> Result<Option<MediaFile>, DbErr>;
    /// Reconcile read: returns the row for `path` whether or not it is
    /// missing, so the indexer can restore it under the same id. The path
    /// is matched exactly, byte for byte, whether or not it is valid UTF-8
    /// (issue #541).
    async fn find_by_path(&self, path: &Path) -> Result<Option<MediaFile>, DbErr>;
    /// Visible read: every present file whose content hash matches, across
    /// every library. Used for duplicate detection.
    async fn find_by_hash(&self, hash: u64) -> Result<Vec<MediaFile>, DbErr>;
    /// Visible read: every present file in the library.
    async fn find_all_by_library(&self, library_id: Uuid) -> Result<Vec<MediaFile>, DbErr>;
    /// Visible read: one page of the library's present files, ordered by
    /// stored path, then id -- at most `limit` of them, strictly after
    /// `after` in that order, or from the first when `None` (issue #190).
    /// Paths compare by their stored text
    /// ([`crate::utils::path_text::to_text`]), as the database compares the
    /// column.
    async fn find_page_by_library(
        &self,
        library_id: Uuid,
        after: Option<LibraryFilePosition>,
        limit: NonZeroU32,
    ) -> Result<Vec<MediaFile>, DbErr>;
    /// Reconcile read: every file in the library, missing ones included. The
    /// scan compares the walk against this.
    async fn find_all_by_library_including_missing(
        &self,
        library_id: Uuid,
    ) -> Result<Vec<MediaFile>, DbErr>;
    /// Visible read: every present file in the library whose path lies
    /// beneath the directory `dir`, at any depth. `dir` is a literal prefix
    /// matched a whole component at a time: `/a/b` holds `/a/b/c.mkv`, never
    /// `/a/bc.mkv`. Used to find the files one NFO can describe without
    /// reading the whole library (issue #184).
    async fn find_all_under(&self, library_id: Uuid, dir: &Path) -> Result<Vec<MediaFile>, DbErr>;
    /// Reconcile read: every file in the library whose content hash is
    /// `hash`, missing ones included. The indexer asks it for the row a new
    /// path might be a moved or renamed file of (issue #180); a file in
    /// another library is never one.
    async fn find_by_library_and_hash_including_missing(
        &self,
        library_id: Uuid,
        hash: u64,
    ) -> Result<Vec<MediaFile>, DbErr>;
    /// Reconcile read: every file in the library whose path lies strictly
    /// beneath the directory `dir`, missing ones included. Beneath by whole
    /// path components: `/a/S1` holds `/a/S1/x.mkv` but not `/a/S10/x.mkv`.
    /// The watcher asks it which rows a changed or removed directory held
    /// (issue #180), rather than reading the whole library per event.
    async fn find_beneath_including_missing(
        &self,
        library_id: Uuid,
        dir: &Path,
    ) -> Result<Vec<MediaFile>, DbErr>;
    /// Visible read.
    async fn find_by_movie_entry_id(&self, movie_entry_id: Uuid) -> Result<Vec<MediaFile>, DbErr>;
    /// Visible read.
    async fn find_by_episode_id(&self, episode_id: Uuid) -> Result<Vec<MediaFile>, DbErr>;
    /// Visible read: every present file of any of these movie entries or
    /// episodes, in no particular order. Empty lists read nothing.
    async fn find_by_contents(
        &self,
        movie_entry_ids: &[Uuid],
        episode_ids: &[Uuid],
    ) -> Result<Vec<MediaFile>, DbErr>;
    /// Every write below refuses a row with no content whose status is
    /// neither `Unknown` nor `Queued`: a file is `Known` (or `Changed`) only as a movie's or an
    /// episode's file. Postgres enforces it with the `files` CHECK
    /// constraint.
    ///
    /// `create` also refuses a path that already has a row, missing or not,
    /// whatever its hash: one row per path (issue #181), which Postgres
    /// enforces with `idx_files_path_unique`.
    async fn create(&self, create: CreateMediaFile) -> Result<MediaFile, DbErr>;
    /// Store a `Queued` row -- unhashed, unprobed, with no content -- for
    /// each of `files` whose path has no row, and return the rows stored. A
    /// path that already has one, missing or not and in any library, is
    /// skipped and its row left as it is. An empty list touches nothing. All
    /// or nothing: a failure stores no row.
    async fn queue(
        &self,
        library_id: Uuid,
        files: Vec<QueuedFile>,
    ) -> Result<Vec<MediaFile>, DbErr>;
    async fn update(&self, update: UpdateMediaFile) -> Result<MediaFile, DbErr>;
    /// Replace `id`'s classification -- content, status and classifier
    /// version -- as a whole, clearing the content when `classification`
    /// carries none. Everything else about the row (its id, hash, probe
    /// results, missing stamp) is left as it is. Used when a scan reclassifies
    /// a file under newer rules (issue #182).
    async fn set_classification(
        &self,
        id: Uuid,
        classification: FileClassification,
    ) -> Result<MediaFile, DbErr>;
    /// Stamp `missing_since = at` on every listed row that is not already
    /// missing, returning how many were newly stamped. A row already missing
    /// keeps its first stamp: the grace period runs from when the file was
    /// first found gone, not from the latest scan that noticed. An empty list
    /// touches nothing.
    async fn mark_missing(&self, ids: Vec<Uuid>, at: DateTime<Utc>) -> Result<u64, DbErr>;
    /// Clear `missing_since` on `id`: the file is back on disk. The row keeps
    /// its id, so everything keyed on it (playback progress) is still there.
    async fn restore(&self, id: Uuid) -> Result<(), DbErr>;
    /// Point each row of `relinks` at the path its file now has -- moved,
    /// renamed, or swapped with another (issue #180) -- recording the size and
    /// modification time found there and clearing `missing_since`; and move
    /// each row of `displaced` to its [`displaced_path`](crate::models::file::displaced_path), stamping it missing
    /// at `at` unless it already is. All or nothing.
    ///
    /// Everything else about a relinked row, its id above all, is kept, so
    /// what is keyed on it (playback progress, its movie or episode, its
    /// streams) follows the file to its new path. Rows may trade paths -- a
    /// swap, a rotation -- within one call: one row per path (issue #181)
    /// holds once the call is done, not step by step. A `Queued` row at a path
    /// a relink takes is deleted: it only said a file was there, and the
    /// relinked row now says which (issue #751).
    ///
    /// Fails, changing nothing, when an id has no row or is named twice, when
    /// two relinks name one path, or when a relink's path is held by a row
    /// neither relinked, displaced nor `Queued`.
    async fn relink(
        &self,
        relinks: Vec<FileRelink>,
        displaced: Vec<Uuid>,
        at: DateTime<Utc>,
    ) -> Result<(), DbErr>;
    /// Hard-delete every listed row that is missing, returning how many went.
    /// A listed row that is present is left alone, so a caller racing a
    /// restore cannot purge a file that came back. An empty list touches
    /// nothing. The `ON DELETE CASCADE` foreign keys take the file's streams
    /// and playback progress with it.
    async fn purge_missing(&self, ids: Vec<Uuid>) -> Result<u64, DbErr>;
    /// Visible read: total number of present files across every library, for
    /// the admin status endpoint (issue #85).
    async fn count_all(&self) -> Result<u64, DbErr>;
}

/// Why [`FileRepository::relink`] refuses an id it has no row for.
pub fn file_not_found(id: Uuid) -> DbErr {
    DbErr::RecordNotFound(format!("File {id} not found"))
}

/// Why [`FileRepository::relink`] refuses an id it is given twice.
pub fn file_named_twice(id: Uuid) -> DbErr {
    DbErr::Custom(format!("file {id} is named twice"))
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory {
    use super::*;
    use crate::models::file::{
        FileIdentity, FileStatus, MediaFileContent, ProbeUpdate, displaced_path, mtime_as_stored,
    };
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    pub struct InMemoryFileRepository {
        pub files: Mutex<HashMap<Uuid, MediaFile>>,
    }

    /// The `files` CHECK constraint the Postgres schema enforces: a row with
    /// no content is `Unknown` or `Queued`.
    fn check_status(file: &MediaFile) -> Result<(), DbErr> {
        if file.content.is_none()
            && !matches!(file.status, FileStatus::Unknown | FileStatus::Queued)
        {
            return Err(DbErr::Custom(format!(
                "files CHECK: file {} has no content but status {:?}",
                file.id, file.status
            )));
        }
        Ok(())
    }

    #[async_trait]
    impl FileRepository for InMemoryFileRepository {
        async fn find_by_id(&self, id: Uuid) -> Result<Option<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .get(&id)
                .filter(|f| f.missing_since.is_none())
                .cloned())
        }

        async fn find_by_path(&self, path: &Path) -> Result<Option<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .find(|f| f.path == path)
                .cloned())
        }

        async fn find_by_hash(&self, hash: u64) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.missing_since.is_none() && f.hash == hash)
                .cloned()
                .collect())
        }

        async fn find_all_by_library(&self, library_id: Uuid) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.missing_since.is_none() && f.library_id == library_id)
                .cloned()
                .collect())
        }

        async fn find_page_by_library(
            &self,
            library_id: Uuid,
            after: Option<LibraryFilePosition>,
            limit: NonZeroU32,
        ) -> Result<Vec<MediaFile>, DbErr> {
            // By the path's text, as Postgres compares the column -- not by
            // `PathBuf`'s component order, which puts `/a/b` before `/a-b`.
            let key = |path: &Path, id: Uuid| (crate::utils::path_text::to_text(path), id);
            let after = after.map(|position| key(&position.path, position.id));
            let mut page: Vec<MediaFile> = self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.missing_since.is_none() && f.library_id == library_id)
                .filter(|f| {
                    after
                        .as_ref()
                        .is_none_or(|after| key(&f.path, f.id) > *after)
                })
                .cloned()
                .collect();
            page.sort_by_key(|f| key(&f.path, f.id));
            page.truncate(limit.get() as usize);
            Ok(page)
        }

        async fn find_all_by_library_including_missing(
            &self,
            library_id: Uuid,
        ) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.library_id == library_id)
                .cloned()
                .collect())
        }

        async fn find_all_under(
            &self,
            library_id: Uuid,
            dir: &Path,
        ) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.missing_since.is_none() && f.library_id == library_id)
                .filter(|f| f.path != dir && f.path.starts_with(dir))
                .cloned()
                .collect())
        }

        async fn find_by_library_and_hash_including_missing(
            &self,
            library_id: Uuid,
            hash: u64,
        ) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.library_id == library_id && f.hash == hash)
                .cloned()
                .collect())
        }

        async fn find_beneath_including_missing(
            &self,
            library_id: Uuid,
            dir: &Path,
        ) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.library_id == library_id && f.path != dir && f.path.starts_with(dir))
                .cloned()
                .collect())
        }

        async fn find_by_movie_entry_id(
            &self,
            movie_entry_id: Uuid,
        ) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| {
                    f.missing_since.is_none()
                        && matches!(&f.content, Some(MediaFileContent::Movie { movie_entry_id: id, .. }) if *id == movie_entry_id)
                })
                .cloned()
                .collect())
        }

        async fn find_by_episode_id(&self, episode_id: Uuid) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| {
                    f.missing_since.is_none()
                        && matches!(&f.content, Some(MediaFileContent::Episode { episode_id: id, .. }) if *id == episode_id)
                })
                .cloned()
                .collect())
        }

        async fn find_by_contents(
            &self,
            movie_entry_ids: &[Uuid],
            episode_ids: &[Uuid],
        ) -> Result<Vec<MediaFile>, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.missing_since.is_none())
                .filter(|f| match &f.content {
                    Some(MediaFileContent::Movie { movie_entry_id, .. }) => {
                        movie_entry_ids.contains(movie_entry_id)
                    }
                    Some(MediaFileContent::Episode { episode_id, .. }) => {
                        episode_ids.contains(episode_id)
                    }
                    None => false,
                })
                .cloned()
                .collect())
        }

        async fn create(&self, create: CreateMediaFile) -> Result<MediaFile, DbErr> {
            let file = MediaFile {
                id: Uuid::new_v4(),
                library_id: create.library_id,
                path: create.path,
                hash: create.hash,
                size_bytes: create.size_bytes,
                mtime: create.mtime.map(mtime_as_stored),
                identity: create.identity.map(FileIdentity::as_stored),
                mime_type: create.mime_type,
                duration: create.duration,
                container_format: create.container_format,
                content: create.content,
                status: create.status,
                scanned_at: chrono::Utc::now(),
                updated_at: chrono::Utc::now(),
                missing_since: None,
                classifier_version: create.classifier_version,
                container_tags: create.container_tags,
            };
            check_status(&file)?;
            let mut files = self.files.lock().unwrap();
            if files.values().any(|stored| stored.path == file.path) {
                return Err(DbErr::Custom(format!(
                    "idx_files_path_unique: a file is already stored at {}",
                    file.path.display()
                )));
            }
            files.insert(file.id, file.clone());
            Ok(file)
        }

        async fn queue(
            &self,
            library_id: Uuid,
            queue: Vec<QueuedFile>,
        ) -> Result<Vec<MediaFile>, DbErr> {
            let mut files = self.files.lock().unwrap();
            let mut held: std::collections::HashSet<PathBuf> =
                files.values().map(|stored| stored.path.clone()).collect();
            let now = chrono::Utc::now();
            let mut queued = Vec::new();
            for QueuedFile { path, size_bytes } in queue {
                if !held.insert(path.clone()) {
                    continue;
                }
                let file = MediaFile {
                    id: Uuid::new_v4(),
                    library_id,
                    path,
                    hash: 0,
                    size_bytes,
                    mtime: None,
                    identity: None,
                    mime_type: None,
                    duration: None,
                    container_format: None,
                    content: None,
                    status: FileStatus::Queued,
                    scanned_at: now,
                    updated_at: now,
                    missing_since: None,
                    classifier_version: 0,
                    container_tags: None,
                };
                files.insert(file.id, file.clone());
                queued.push(file);
            }
            Ok(queued)
        }

        async fn update(&self, update: UpdateMediaFile) -> Result<MediaFile, DbErr> {
            let mut files = self.files.lock().unwrap();
            let stored = files
                .get_mut(&update.id)
                .ok_or(DbErr::RecordNotFound(format!(
                    "File {} not found",
                    update.id
                )))?;
            // Applied to a copy, so a write the CHECK refuses changes nothing.
            let mut updated = stored.clone();
            let file = &mut updated;
            if let Some(hash) = update.hash {
                file.hash = hash;
            }
            if let Some(size) = update.size_bytes {
                file.size_bytes = size;
            }
            if let Some(mtime) = update.mtime {
                file.mtime = Some(mtime_as_stored(mtime));
            }
            if let Some(identity) = update.identity {
                file.identity = Some(identity.as_stored());
            }
            match update.probe {
                ProbeUpdate::Keep => {}
                ProbeUpdate::Set {
                    mime_type,
                    duration,
                    container_format,
                    container_tags,
                } => {
                    file.mime_type = Some(mime_type);
                    file.duration = duration;
                    file.container_format = Some(container_format);
                    file.container_tags = Some(container_tags);
                }
                ProbeUpdate::Clear => {
                    file.mime_type = None;
                    file.duration = None;
                    file.container_format = None;
                    file.container_tags = None;
                }
            }
            if let Some(status) = update.status {
                file.status = status;
            }
            if let Some(content) = update.content {
                file.content = Some(content);
            }
            file.updated_at = chrono::Utc::now();
            check_status(&updated)?;
            *stored = updated.clone();
            Ok(updated)
        }

        async fn set_classification(
            &self,
            id: Uuid,
            classification: FileClassification,
        ) -> Result<MediaFile, DbErr> {
            let FileClassification {
                content,
                status,
                classifier_version,
            } = classification;
            let mut files = self.files.lock().unwrap();
            let stored = files
                .get_mut(&id)
                .ok_or(DbErr::RecordNotFound(format!("File {id} not found")))?;
            let mut file = stored.clone();
            file.content = content;
            file.status = status;
            file.classifier_version = classifier_version;
            file.updated_at = chrono::Utc::now();
            check_status(&file)?;
            *stored = file.clone();
            Ok(file)
        }

        async fn mark_missing(&self, ids: Vec<Uuid>, at: DateTime<Utc>) -> Result<u64, DbErr> {
            let mut files = self.files.lock().unwrap();
            let mut count = 0u64;
            for id in ids {
                if let Some(file) = files.get_mut(&id)
                    && file.missing_since.is_none()
                {
                    file.missing_since = Some(at);
                    count += 1;
                }
            }
            Ok(count)
        }

        async fn restore(&self, id: Uuid) -> Result<(), DbErr> {
            if let Some(file) = self.files.lock().unwrap().get_mut(&id) {
                file.missing_since = None;
            }
            Ok(())
        }

        async fn relink(
            &self,
            relinks: Vec<FileRelink>,
            displaced: Vec<Uuid>,
            at: DateTime<Utc>,
        ) -> Result<(), DbErr> {
            let mut files = self.files.lock().unwrap();
            let mut moving = std::collections::HashSet::new();
            for id in relinks
                .iter()
                .map(|relink| relink.id)
                .chain(displaced.iter().copied())
            {
                if !files.contains_key(&id) {
                    return Err(file_not_found(id));
                }
                if !moving.insert(id) {
                    return Err(file_named_twice(id));
                }
            }
            let mut targets = std::collections::HashSet::new();
            for relink in &relinks {
                let held = files.values().any(|stored| {
                    stored.path == relink.path
                        && stored.status != FileStatus::Queued
                        && !moving.contains(&stored.id)
                });
                if held || !targets.insert(relink.path.clone()) {
                    return Err(DbErr::Custom(format!(
                        "idx_files_path_unique: a file is already stored at {}",
                        relink.path.display()
                    )));
                }
            }
            files.retain(|id, stored| {
                stored.status != FileStatus::Queued
                    || moving.contains(id)
                    || !targets.contains(&stored.path)
            });
            let now = chrono::Utc::now();
            for id in displaced {
                let stored = files.get_mut(&id).expect("checked above");
                stored.path = displaced_path(&stored.path, id);
                stored.missing_since.get_or_insert(at);
                stored.updated_at = now;
            }
            for FileRelink {
                id,
                path,
                size_bytes,
                mtime,
                identity,
            } in relinks
            {
                let stored = files.get_mut(&id).expect("checked above");
                stored.path = path;
                stored.size_bytes = size_bytes;
                stored.mtime = mtime.map(mtime_as_stored);
                stored.identity = identity.map(FileIdentity::as_stored);
                stored.missing_since = None;
                stored.updated_at = now;
            }
            Ok(())
        }

        async fn purge_missing(&self, ids: Vec<Uuid>) -> Result<u64, DbErr> {
            let mut files = self.files.lock().unwrap();
            let mut count = 0u64;
            for id in ids {
                if files.get(&id).is_some_and(|f| f.missing_since.is_some()) {
                    files.remove(&id);
                    count += 1;
                }
            }
            Ok(count)
        }

        async fn count_all(&self) -> Result<u64, DbErr> {
            Ok(self
                .files
                .lock()
                .unwrap()
                .values()
                .filter(|f| f.missing_since.is_none())
                .count() as u64)
        }
    }
}

#[mutants::skip]
#[cfg(any(test, feature = "test-utils"))]
pub mod in_memory_fixture {
    use uuid::Uuid;

    use super::FileRepository;
    use super::in_memory::InMemoryFileRepository;
    use crate::repositories::contract::fixture::FileRepositoryFixture;

    /// The hermetic instantiation of the shared contract. The in-memory store
    /// enforces no referential integrity, so a fresh v4 UUID is a valid parent;
    /// the Postgres fixture in `beam-index` inserts real rows for the same
    /// calls.
    #[derive(Debug, Default)]
    pub struct InMemoryFixture {
        repo: InMemoryFileRepository,
    }

    #[async_trait::async_trait]
    impl FileRepositoryFixture for InMemoryFixture {
        fn repo(&self) -> &dyn FileRepository {
            &self.repo
        }

        async fn new_library(&self) -> Uuid {
            Uuid::new_v4()
        }

        async fn new_movie_entry(&self, _library_id: Uuid) -> Uuid {
            Uuid::new_v4()
        }

        async fn new_episode(&self, _library_id: Uuid) -> Uuid {
            Uuid::new_v4()
        }
    }
}

#[cfg(test)]
mod contract_over_in_memory {
    async fn setup() -> super::in_memory_fixture::InMemoryFixture {
        super::in_memory_fixture::InMemoryFixture::default()
    }

    crate::file_repository_contract!(setup);
}
