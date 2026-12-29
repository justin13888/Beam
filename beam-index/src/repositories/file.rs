use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::prelude::DateTimeWithTimeZone;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use beam_domain::models::file::container_tags_json;
use beam_domain::models::{
    CreateMediaFile, FileClassification, FileRelink, LibraryFilePosition, MediaFile,
    MediaFileContent, ProbeUpdate, QueuedFile, UpdateMediaFile, displaced_path,
};
use beam_domain::repositories::file::{file_named_twice, file_not_found};
use beam_domain::utils::path_text::{from_text, to_text};

/// The `files` columns a file's content is stored in.
#[derive(Debug, Default)]
struct ContentColumns {
    movie_entry_id: Option<Uuid>,
    episode_id: Option<Uuid>,
    last_episode_number: Option<i32>,
    part_number: Option<i32>,
}

/// The columns `content` is stored in. Exactly one of `movie_entry_id` and
/// `episode_id` is set for classified content, neither for none; a movie
/// file's part and an episode file's range sit beside their own id only.
fn content_columns(content: Option<MediaFileContent>) -> ContentColumns {
    match content {
        Some(MediaFileContent::Movie {
            movie_entry_id,
            part_number,
        }) => ContentColumns {
            movie_entry_id: Some(movie_entry_id),
            part_number: part_number.map(|n| n as i32),
            ..ContentColumns::default()
        },
        Some(MediaFileContent::Episode {
            episode_id,
            last_episode_number,
        }) => ContentColumns {
            episode_id: Some(episode_id),
            last_episode_number: last_episode_number.map(|n| n as i32),
            ..ContentColumns::default()
        },
        None => ContentColumns::default(),
    }
}

use beam_domain::repositories::FileRepository;

/// How many rows one statement names when the library sets the length of the list.
/// `queue` binds the most, nine parameters for each, well inside the 65,535 a
/// Postgres statement may bind.
pub(super) const ROW_BATCH: usize = 1_000;

/// SQL-based implementation of the FileRepository trait.
#[derive(Debug, Clone)]
pub struct SqlFileRepository {
    db: Arc<DatabaseConnection>,
}

impl SqlFileRepository {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl FileRepository for SqlFileRepository {
    async fn find_by_id(&self, id: Uuid) -> Result<Option<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::EntityTrait;

        use sea_orm::{ColumnTrait, QueryFilter};

        let model = files::Entity::find_by_id(id)
            .filter(files::Column::MissingSince.is_null())
            .one(self.db.as_ref())
            .await?;
        Ok(model.map(MediaFile::from))
    }

    /// A reconcile read: deliberately no `missing_since` filter.
    async fn find_by_path(&self, path: &Path) -> Result<Option<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let model = files::Entity::find()
            .filter(files::Column::FilePath.eq(to_text(path)))
            .one(self.db.as_ref())
            .await?;

        Ok(model.map(MediaFile::from))
    }

    async fn find_by_hash(&self, hash: u64) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::HashXxh3.eq(hash as i64))
            .filter(files::Column::MissingSince.is_null())
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_all_by_library(&self, library_id: Uuid) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::LibraryId.eq(library_id))
            .filter(files::Column::MissingSince.is_null())
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_page_by_library(
        &self,
        library_id: Uuid,
        after: Option<LibraryFilePosition>,
        limit: NonZeroU32,
    ) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

        let mut select = files::Entity::find()
            .filter(files::Column::LibraryId.eq(library_id))
            .filter(files::Column::MissingSince.is_null());
        if let Some(LibraryFilePosition { path, id }) = after {
            let path = to_text(&path);
            select = select.filter(
                Condition::any()
                    .add(files::Column::FilePath.gt(path.clone()))
                    .add(
                        Condition::all()
                            .add(files::Column::FilePath.eq(path))
                            .add(files::Column::Id.gt(id)),
                    ),
            );
        }
        let models = select
            .order_by_asc(files::Column::FilePath)
            .order_by_asc(files::Column::Id)
            .limit(u64::from(limit.get()))
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_all_by_library_including_missing(
        &self,
        library_id: Uuid,
    ) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::LibraryId.eq(library_id))
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_all_under(&self, library_id: Uuid, dir: &Path) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::sea_query::Expr;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        // `starts_with` rather than `LIKE`: the directory is a literal, and a
        // `_` or `%` in a folder name is not a wildcard. The separator makes
        // the prefix match whole components only.
        let mut prefix = to_text(dir);
        if !prefix.ends_with(std::path::MAIN_SEPARATOR) {
            prefix.push(std::path::MAIN_SEPARATOR);
        }
        let models = files::Entity::find()
            .filter(files::Column::LibraryId.eq(library_id))
            .filter(files::Column::MissingSince.is_null())
            .filter(Expr::cust_with_values(
                r#"starts_with("files"."file_path", $1)"#,
                [prefix],
            ))
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    /// A reconcile read: no `missing_since` filter. Served by
    /// `idx_files_hash`.
    async fn find_by_library_and_hash_including_missing(
        &self,
        library_id: Uuid,
        hash: u64,
    ) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::HashXxh3.eq(hash as i64))
            .filter(files::Column::LibraryId.eq(library_id))
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_beneath_including_missing(
        &self,
        library_id: Uuid,
        dir: &Path,
    ) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::sea_query::LikeExpr;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::LibraryId.eq(library_id))
            .filter(
                files::Column::FilePath
                    .like(LikeExpr::new(super::beneath_pattern(dir)).escape('\\')),
            )
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_by_movie_entry_id(&self, movie_entry_id: Uuid) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::MovieEntryId.eq(movie_entry_id))
            .filter(files::Column::MissingSince.is_null())
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_by_episode_id(&self, episode_id: Uuid) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let models = files::Entity::find()
            .filter(files::Column::EpisodeId.eq(episode_id))
            .filter(files::Column::MissingSince.is_null())
            .all(self.db.as_ref())
            .await?;

        Ok(models.into_iter().map(MediaFile::from).collect())
    }

    async fn find_by_contents(
        &self,
        movie_entry_ids: &[Uuid],
        episode_ids: &[Uuid],
    ) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        let mut found = Vec::new();
        for (column, ids) in [
            (files::Column::MovieEntryId, movie_entry_ids),
            (files::Column::EpisodeId, episode_ids),
        ] {
            for batch in ids.chunks(ROW_BATCH) {
                let models = files::Entity::find()
                    .filter(column.is_in(batch.iter().copied()))
                    .filter(files::Column::MissingSince.is_null())
                    .all(self.db.as_ref())
                    .await?;
                found.extend(models.into_iter().map(MediaFile::from));
            }
        }
        Ok(found)
    }

    async fn create(&self, create: CreateMediaFile) -> Result<MediaFile, DbErr> {
        use beam_entity::files;
        use chrono::Utc;
        use sea_orm::{ActiveModelTrait, Set};

        let now = Utc::now();
        let ContentColumns {
            movie_entry_id,
            episode_id,
            last_episode_number,
            part_number,
        } = content_columns(create.content);

        let new_file = files::ActiveModel {
            id: Set(uuid::Uuid::new_v4()),
            library_id: Set(create.library_id),
            file_path: Set(to_text(&create.path)),
            hash_xxh3: Set(create.hash as i64),
            file_size: Set(create.size_bytes as i64),
            mime_type: Set(create.mime_type),
            duration_secs: Set(create.duration.map(|d| d.as_secs_f64())),
            container_format: Set(create.container_format),
            language: Set(None),
            quality: Set(None),
            release_group: Set(None),
            movie_entry_id: Set(movie_entry_id),
            episode_id: Set(episode_id),
            scanned_at: Set(now.into()),
            updated_at: Set(now.into()),
            file_status: Set(create.status.into()),
            mtime: Set(create.mtime.map(|d| d.into())),
            inode: Set(create.identity.map(|identity| identity.inode as i64)),
            ctime: Set(create.identity.map(|identity| identity.ctime.into())),
            missing_since: Set(None),
            last_episode_number: Set(last_episode_number),
            part_number: Set(part_number),
            classifier_version: Set(create.classifier_version as i16),
            container_tags: Set(create.container_tags.as_ref().map(container_tags_json)),
        };

        let result = new_file.insert(self.db.as_ref()).await?;
        Ok(MediaFile::from(result))
    }

    async fn queue(
        &self,
        library_id: Uuid,
        files: Vec<QueuedFile>,
    ) -> Result<Vec<MediaFile>, DbErr> {
        use beam_entity::files;
        use sea_orm::{EntityTrait, Set, TransactionTrait, TryInsertResult};

        if files.is_empty() {
            return Ok(Vec::new());
        }
        // One transaction, rolled back when dropped unfinished: a caller told
        // of a failure is never told of the rows, so none may be left behind.
        let txn = self.db.begin().await?;
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        let mut queued = Vec::with_capacity(files.len());
        for batch in files.chunks(ROW_BATCH) {
            let rows = batch
                .iter()
                .map(|QueuedFile { path, size_bytes }| files::ActiveModel {
                    id: Set(Uuid::new_v4()),
                    library_id: Set(library_id),
                    file_path: Set(to_text(path)),
                    hash_xxh3: Set(0),
                    file_size: Set(*size_bytes as i64),
                    scanned_at: Set(now),
                    updated_at: Set(now),
                    file_status: Set(files::FileStatus::Queued),
                    classifier_version: Set(0),
                    ..Default::default()
                });
            let inserted = files::Entity::insert_many(rows)
                .on_conflict_do_nothing_on([files::Column::FilePath])
                .exec_with_returning_many(&txn)
                .await?;
            match inserted {
                TryInsertResult::Inserted(models) => {
                    queued.extend(models.into_iter().map(MediaFile::from));
                }
                TryInsertResult::Empty | TryInsertResult::Conflicted => {}
            }
        }
        txn.commit().await?;
        Ok(queued)
    }

    async fn update(&self, update: UpdateMediaFile) -> Result<MediaFile, DbErr> {
        use beam_entity::files;
        use sea_orm::{ActiveModelTrait, Set};

        let mut active_model: files::ActiveModel = files::ActiveModel {
            id: Set(update.id),
            ..Default::default()
        };

        if let Some(hash) = update.hash {
            active_model.hash_xxh3 = Set(hash as i64);
        }
        if let Some(size) = update.size_bytes {
            active_model.file_size = Set(size as i64);
        }
        if let Some(mtime) = update.mtime {
            active_model.mtime = Set(Some(mtime.into()));
        }
        if let Some(identity) = update.identity {
            active_model.inode = Set(Some(identity.inode as i64));
            active_model.ctime = Set(Some(identity.ctime.into()));
        }
        match update.probe {
            ProbeUpdate::Keep => {}
            ProbeUpdate::Set {
                mime_type,
                duration,
                container_format,
                container_tags,
            } => {
                active_model.mime_type = Set(Some(mime_type));
                active_model.duration_secs = Set(duration.map(|d| d.as_secs_f64()));
                active_model.container_format = Set(Some(container_format));
                active_model.container_tags = Set(Some(container_tags_json(&container_tags)));
            }
            ProbeUpdate::Clear => {
                active_model.mime_type = Set(None);
                active_model.duration_secs = Set(None);
                active_model.container_format = Set(None);
                active_model.container_tags = Set(None);
            }
        }
        if let Some(status) = update.status {
            active_model.file_status = Set(status.into());
        }

        if let Some(content) = update.content {
            let ContentColumns {
                movie_entry_id,
                episode_id,
                last_episode_number,
                part_number,
            } = content_columns(Some(content));
            active_model.movie_entry_id = Set(movie_entry_id);
            active_model.episode_id = Set(episode_id);
            active_model.last_episode_number = Set(last_episode_number);
            active_model.part_number = Set(part_number);
        }

        active_model.updated_at = Set(chrono::Utc::now().into());

        let result = active_model.update(self.db.as_ref()).await?;
        Ok(MediaFile::from(result))
    }

    async fn set_classification(
        &self,
        id: Uuid,
        classification: FileClassification,
    ) -> Result<MediaFile, DbErr> {
        use beam_entity::files;
        use sea_orm::{ActiveModelTrait, Set};

        let FileClassification {
            content,
            status,
            classifier_version,
        } = classification;
        let ContentColumns {
            movie_entry_id,
            episode_id,
            last_episode_number,
            part_number,
        } = content_columns(content);
        let result = files::ActiveModel {
            id: Set(id),
            movie_entry_id: Set(movie_entry_id),
            episode_id: Set(episode_id),
            last_episode_number: Set(last_episode_number),
            part_number: Set(part_number),
            file_status: Set(status.into()),
            classifier_version: Set(classifier_version as i16),
            updated_at: Set(chrono::Utc::now().into()),
            ..Default::default()
        }
        .update(self.db.as_ref())
        .await?;
        Ok(MediaFile::from(result))
    }

    async fn mark_missing(&self, ids: Vec<Uuid>, at: DateTime<Utc>) -> Result<u64, DbErr> {
        use beam_entity::files;
        use sea_orm::sea_query::Expr;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        // `missing_since IS NULL` keeps the first stamp on a row that is
        // already missing: the grace period runs from when the file was first
        // found gone. It also makes a batch safe to repeat, so the batches
        // share no transaction: after a failure the next scan marks the rest.
        let stamp: DateTimeWithTimeZone = at.into();
        let mut marked = 0;
        for batch in ids.chunks(ROW_BATCH) {
            marked += files::Entity::update_many()
                .col_expr(files::Column::MissingSince, Expr::value(stamp))
                .filter(files::Column::Id.is_in(batch.iter().copied()))
                .filter(files::Column::MissingSince.is_null())
                .exec(self.db.as_ref())
                .await?
                .rows_affected;
        }
        Ok(marked)
    }

    async fn restore(&self, id: Uuid) -> Result<(), DbErr> {
        use beam_entity::files;
        use sea_orm::sea_query::Expr;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        files::Entity::update_many()
            .col_expr(
                files::Column::MissingSince,
                Expr::value(Option::<DateTimeWithTimeZone>::None),
            )
            .filter(files::Column::Id.eq(id))
            .exec(self.db.as_ref())
            .await?;
        Ok(())
    }

    async fn relink(
        &self,
        relinks: Vec<FileRelink>,
        displaced: Vec<Uuid>,
        at: DateTime<Utc>,
    ) -> Result<(), DbErr> {
        use beam_entity::files;
        use sea_orm::{
            ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set, TransactionTrait,
        };

        if relinks.is_empty() && displaced.is_empty() {
            return Ok(());
        }
        let mut named = std::collections::HashSet::new();
        for id in relinks
            .iter()
            .map(|relink| relink.id)
            .chain(displaced.iter().copied())
        {
            if !named.insert(id) {
                return Err(file_named_twice(id));
            }
        }
        // `idx_files_path_unique` is checked per statement, so rows trading
        // paths cannot be written straight to their new ones: each relinked
        // row first steps aside to a path only it can hold, and only then
        // takes its new one. A path held by a row outside the call, or named
        // twice, still fails the unique index, and the transaction -- rolled
        // back when dropped unfinished -- leaves every row as it was.
        let txn = self.db.begin().await?;
        let now: DateTimeWithTimeZone = chrono::Utc::now().into();
        for batch in relinks.chunks(ROW_BATCH) {
            files::Entity::delete_many()
                .filter(files::Column::FilePath.is_in(batch.iter().map(|r| to_text(&r.path))))
                .filter(files::Column::FileStatus.eq(files::FileStatus::Queued))
                .exec(&txn)
                .await?;
        }
        let stored = |id: Uuid| {
            let txn = &txn;
            async move {
                files::Entity::find_by_id(id)
                    .one(txn)
                    .await?
                    .ok_or_else(|| file_not_found(id))
            }
        };
        for id in displaced {
            let row = stored(id).await?;
            let parked = displaced_path(&from_text(&row.file_path), id);
            files::ActiveModel {
                id: Set(id),
                file_path: Set(to_text(&parked)),
                missing_since: Set(Some(row.missing_since.unwrap_or_else(|| at.into()))),
                updated_at: Set(now),
                ..Default::default()
            }
            .update(&txn)
            .await?;
        }
        for relink in &relinks {
            let row = stored(relink.id).await?;
            files::ActiveModel {
                id: Set(relink.id),
                file_path: Set(format!("{}.beam-relinking-{}", row.file_path, relink.id)),
                ..Default::default()
            }
            .update(&txn)
            .await?;
        }
        for FileRelink {
            id,
            path,
            size_bytes,
            mtime,
            identity,
        } in relinks
        {
            files::ActiveModel {
                id: Set(id),
                file_path: Set(to_text(&path)),
                file_size: Set(size_bytes as i64),
                mtime: Set(mtime.map(|d| d.into())),
                inode: Set(identity.map(|identity| identity.inode as i64)),
                ctime: Set(identity.map(|identity| identity.ctime.into())),
                missing_since: Set(None),
                updated_at: Set(now),
                ..Default::default()
            }
            .update(&txn)
            .await?;
        }
        txn.commit().await
    }

    async fn purge_missing(&self, ids: Vec<Uuid>) -> Result<u64, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        // The `IS NOT NULL` guard is what makes this the only hard delete a
        // present file can never reach: a row restored after the caller read
        // it is skipped rather than purged.
        let mut purged = 0;
        for batch in ids.chunks(ROW_BATCH) {
            purged += files::Entity::delete_many()
                .filter(files::Column::Id.is_in(batch.iter().copied()))
                .filter(files::Column::MissingSince.is_not_null())
                .exec(self.db.as_ref())
                .await?
                .rows_affected;
        }
        Ok(purged)
    }

    async fn count_all(&self) -> Result<u64, DbErr> {
        use beam_entity::files;
        use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};

        files::Entity::find()
            .filter(files::Column::MissingSince.is_null())
            .count(self.db.as_ref())
            .await
    }
}
