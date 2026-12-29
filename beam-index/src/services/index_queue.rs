//! Queueing: listing the files a scan has found before it has indexed them
//! (issue #751). A walk and a stat are quick; hashing and probing are not,
//! and a library's files are shown from its rows.

use super::*;
use beam_domain::models::file::QueuedFile;

impl LocalIndexService {
    /// Give each of `files` -- walked files no row records -- a row that says
    /// only that it is there, waiting to be indexed, and add those rows to
    /// `queued`, the library's queued rows by path. A file already in
    /// `queued` keeps its row, shown again if it had been marked missing. A
    /// file with no stat in `walked_stats` is left out.
    ///
    /// The rows are a convenience and the scan is not: a failure to store
    /// them is logged, and the files are indexed all the same.
    pub(super) async fn queue_new_files(
        &self,
        library: &Library,
        files: impl Iterator<Item = &PathBuf>,
        walked_stats: &HashMap<PathBuf, FileStat>,
        queued: &mut HashMap<PathBuf, MediaFile>,
    ) {
        let mut unlisted = Vec::new();
        for path in files {
            if let Some(row) = queued.get_mut(path) {
                match self.restore_if_missing(row).await {
                    Ok(_) => row.missing_since = None,
                    Err(e) => {
                        warn!(path = %path.display(), error = %e, "could not list a queued file again");
                    }
                }
            } else if let Some(stat) = walked_stats.get(path) {
                unlisted.push(QueuedFile {
                    path: path.clone(),
                    size_bytes: stat.size,
                });
            }
        }
        if unlisted.is_empty() {
            return;
        }
        match self.file_repo.queue(library.id, unlisted).await {
            Ok(rows) => queued.extend(rows.into_iter().map(|row| (row.path.clone(), row))),
            Err(e) => {
                warn!(library_id = %library.id, error = %e, "could not list the files waiting to be indexed");
            }
        }
    }

    /// Store `create`, a file just indexed: in the row it was `queued` under,
    /// which keeps its id, or in a new one.
    ///
    /// The queued row stops being one with the last write, so a scan cut
    /// short between the two indexes the file again.
    pub(super) async fn record_new_file(
        &self,
        queued: Option<&MediaFile>,
        create: CreateMediaFile,
    ) -> Result<MediaFile, DbErr> {
        let Some(queued) = queued else {
            return self.file_repo.create(create).await;
        };
        let CreateMediaFile {
            library_id: _,
            path: _,
            hash,
            size_bytes,
            mtime,
            identity,
            mime_type,
            duration,
            container_format,
            content,
            status,
            classifier_version,
            container_tags,
        } = create;
        let probe = match (mime_type, container_format) {
            (Some(mime_type), Some(container_format)) => ProbeUpdate::Set {
                mime_type,
                duration,
                container_format,
                container_tags: container_tags.unwrap_or_default(),
            },
            _ => ProbeUpdate::Clear,
        };
        self.file_repo
            .update(UpdateMediaFile {
                id: queued.id,
                hash: Some(hash),
                size_bytes: Some(size_bytes),
                mtime,
                identity,
                probe,
                content: None,
                status: None,
            })
            .await?;
        self.file_repo
            .set_classification(
                queued.id,
                FileClassification {
                    content,
                    status,
                    classifier_version,
                },
            )
            .await
    }
}
