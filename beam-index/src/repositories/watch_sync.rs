//! SQL implementation of [`WatchSyncRepository`] (issues #726 and #727), and
//! what the repositories that change watched state and links store for it, each
//! in its own transaction.
//!
//! Every one of those transactions locks the row of the user it is about
//! first. So a play is either in the history a new link starts with, or finds
//! the link, and a change made here and one from Stacks never both read a
//! title before either writes it.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::prelude::DateTimeWithTimeZone;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbErr, FromQueryResult, TransactionTrait, Value,
};
use uuid::Uuid;

use beam_domain::models::watch_state::WatchTarget;
use beam_domain::models::watch_sync::{
    BEFORE_POSITION, POSITION_INTERVAL, ReceivedChange, SyncedRow, SyncedTitle, TitleAnswer,
    TitleToAsk, WaitingChange, WatchChange, WatchPosition,
};
use beam_domain::repositories::WatchSyncRepository;

use super::watch_state::{AT_END, key, key_column, placeholders, statement, target_columns};

/// SQL-based implementation of the WatchSyncRepository trait.
#[derive(Debug, Clone)]
pub struct SqlWatchSyncRepository {
    db: Arc<DatabaseConnection>,
}

impl SqlWatchSyncRepository {
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self { db }
    }
}

#[derive(Debug, FromQueryResult)]
struct Id {
    id: Uuid,
}

/// Locks `user_id` against any other change to what they watched or to their
/// link, and returns their active link.
pub(crate) async fn lock_user<C: ConnectionTrait>(
    txn: &C,
    user_id: Uuid,
) -> Result<Option<Uuid>, DbErr> {
    txn.execute_raw(statement(
        "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
        vec![user_id.into()],
    ))
    .await?;
    // A statement of its own: it sees a link made while the first one waited.
    let link = Id::find_by_statement(statement(
        "SELECT id FROM stacks_links WHERE user_id = $1 AND ended_at IS NULL",
        vec![user_id.into()],
    ))
    .one(txn)
    .await?;
    Ok(link.map(|link| link.id))
}

/// [`lock_user`] for a merge of two titles, which changes what every user
/// watched: locks all who have an active link, before anything else is.
pub(crate) async fn lock_linked_users<C: ConnectionTrait>(txn: &C) -> Result<(), DbErr> {
    txn.execute_raw(statement(
        "SELECT id FROM users \
          WHERE id IN (SELECT user_id FROM stacks_links WHERE ended_at IS NULL) \
          ORDER BY id FOR NO KEY UPDATE",
        Vec::new(),
    ))
    .await?;
    Ok(())
}

/// Those of `targets` -- all movies, or all episodes -- that watching to the
/// end would not count another play of. Locked, so that stays so.
pub(crate) async fn at_end<C: ConnectionTrait>(
    txn: &C,
    user_id: Uuid,
    targets: &[WatchTarget],
) -> Result<HashSet<Uuid>, DbErr> {
    let Some(first) = targets.first() else {
        return Ok(HashSet::new());
    };
    let column = key_column(*first);
    let mut values: Vec<Value> = vec![user_id.into()];
    values.extend(targets.iter().map(|target| Value::from(key(*target))));
    let sql = format!(
        "SELECT {column} AS id FROM watch_state \
         WHERE user_id = $1 AND {column} IN ({}) AND {AT_END} FOR UPDATE",
        placeholders(2, targets.len())
    );
    let found = Id::find_by_statement(statement(sql, values))
        .all(txn)
        .await?;
    Ok(found.into_iter().map(|row| row.id).collect())
}

/// Stores that the user of `link` made `change` to each of `targets` -- all
/// movies, or all episodes -- at `at`.
pub(crate) async fn changed_here<C: ConnectionTrait>(
    txn: &C,
    link: Uuid,
    targets: &[WatchTarget],
    at: DateTime<Utc>,
    change: WatchChange,
) -> Result<(), DbErr> {
    if targets.is_empty() {
        return Ok(());
    }
    queue(txn, link, targets, at, change, at).await?;
    match change {
        WatchChange::Play { .. } | WatchChange::Unwatched => {
            note(txn, link, targets, CHANGED_AT, at).await
        }
        WatchChange::Progress(None) => note(txn, link, targets, CLEARED_AT, at).await,
        // The row says when.
        WatchChange::Progress(Some(_)) => Ok(()),
    }
}

/// Puts `change` in the outbox of `link` for each of `targets`. A position
/// waits from `since`.
async fn queue<C: ConnectionTrait>(
    txn: &C,
    link: Uuid,
    targets: &[WatchTarget],
    at: DateTime<Utc>,
    change: WatchChange,
    since: DateTime<Utc>,
) -> Result<(), DbErr> {
    let (is_play, watched_at, by_hand, plays) = match change {
        WatchChange::Play {
            watched_at,
            by_hand,
            plays,
        } => (true, watched_at, by_hand, plays.map(to_i32)),
        WatchChange::Unwatched => (false, None, false, None),
        WatchChange::Progress(position) => {
            for target in targets {
                queue_position(txn, link, *target, at, position, since).await?;
            }
            return Ok(());
        }
    };
    let mut values: Vec<Value> = vec![
        link.into(),
        at.into(),
        is_play.into(),
        watched_at.into(),
        by_hand.into(),
        plays.into(),
    ];
    let mut tuples = Vec::with_capacity(targets.len());
    for target in targets {
        let (movie_id, episode_id, show_id) = target_columns(*target);
        let n = values.len();
        tuples.push(format!(
            "($1, ${}, ${}, ${}, $2, $3, $4, $5, $6)",
            n + 1,
            n + 2,
            n + 3
        ));
        values.extend([movie_id.into(), episode_id.into(), show_id.into()]);
    }
    let sql = format!(
        "INSERT INTO stacks_outbox (link_id, movie_id, episode_id, show_id, at, is_play, \
                                    watched_at, by_hand, plays) VALUES {}",
        tuples.join(", ")
    );
    txn.execute_raw(statement(sql, values)).await?;
    Ok(())
}

/// Puts a position in the outbox of `link`, in place of the one of `target`
/// that waits there. It waits no longer than that one would have, so a title
/// that is being played is not put off for ever.
///
/// It has an id of its own: the one it replaces may be on its way to Stacks,
/// which ignores an id it has seen.
async fn queue_position<C: ConnectionTrait>(
    txn: &C,
    link: Uuid,
    target: WatchTarget,
    at: DateTime<Utc>,
    position: Option<WatchPosition>,
    since: DateTime<Utc>,
) -> Result<(), DbErr> {
    let ms = |ms: u64| i64::try_from(ms).unwrap_or(i64::MAX);
    let (movie_id, episode_id, show_id) = target_columns(target);
    let sql = format!(
        "WITH replaced AS (DELETE FROM stacks_outbox \
                            WHERE link_id = $1 AND {} = $2 AND is_progress \
                            RETURNING not_before) \
         INSERT INTO stacks_outbox (link_id, movie_id, episode_id, show_id, at, is_play, \
                                    is_progress, position_ms, duration_ms, file_id, not_before) \
         SELECT $1, $3, $4, $5, $6, false, true, $7, $8, $9, \
                coalesce((SELECT max(not_before) FROM replaced), $10)",
        key_column(target)
    );
    txn.execute_raw(statement(
        sql,
        vec![
            link.into(),
            key(target).into(),
            movie_id.into(),
            episode_id.into(),
            show_id.into(),
            at.into(),
            position.map(|it| ms(it.position_ms)).into(),
            position.and_then(|it| it.duration_ms).map(ms).into(),
            position.and_then(|it| it.file_id).into(),
            (since + POSITION_INTERVAL).into(),
        ],
    ))
    .await?;
    Ok(())
}

/// The columns of `stacks_title_changes` that say when.
const CHANGED_AT: &str = "changed_at";
const CLEARED_AT: &str = "cleared_at";

/// Stores `at` in the column `when` of each of `targets`.
async fn note<C: ConnectionTrait>(
    txn: &C,
    link: Uuid,
    targets: &[WatchTarget],
    when: &str,
    at: DateTime<Utc>,
) -> Result<(), DbErr> {
    let Some(first) = targets.first() else {
        return Ok(());
    };
    let column = key_column(*first);
    let mut values: Vec<Value> = vec![link.into(), at.into()];
    values.extend(targets.iter().map(|target| Value::from(key(*target))));
    let tuples: Vec<_> = (3..values.len() + 1)
        .map(|n| format!("($1, $2, ${n})"))
        .collect();
    let sql = format!(
        "INSERT INTO stacks_title_changes (link_id, {when}, {column}) VALUES {} \
         ON CONFLICT (link_id, {column}) DO UPDATE SET {when} = excluded.{when}",
        tuples.join(", ")
    );
    txn.execute_raw(statement(sql, values)).await?;
    Ok(())
}

/// What a link starts with: everything its user has watched goes in the
/// outbox, last played last, and then every position. No title there is now is
/// asked for, because Stacks sends its own.
pub(crate) async fn begin_link<C: ConnectionTrait>(
    txn: &C,
    link: Uuid,
    user_id: Uuid,
) -> Result<(), DbErr> {
    txn.execute_raw(statement(
        "INSERT INTO stacks_outbox (link_id, movie_id, episode_id, show_id, at, is_play, \
                                    watched_at, plays) \
         SELECT $1, movie_id, episode_id, show_id, finished_at, true, finished_at, \
                greatest(play_count, 1) \
           FROM watch_state, LATERAL (SELECT CASE WHEN round(position_secs * 1000) > 0 \
                                                  THEN last_played_at - make_interval(secs => $3) \
                                                  ELSE last_played_at END AS finished_at) AS it \
          WHERE user_id = $2 AND completed ORDER BY finished_at, id",
        vec![
            link.into(),
            user_id.into(),
            BEFORE_POSITION.as_seconds_f64().into(),
        ],
    ))
    .await?;
    txn.execute_raw(statement(
        "INSERT INTO stacks_outbox (link_id, movie_id, episode_id, show_id, at, is_play, \
                                    is_progress, position_ms, duration_ms, file_id, not_before) \
         SELECT $1, movie_id, episode_id, show_id, last_played_at, false, true, \
                round(position_secs * 1000), nullif(round(duration_secs * 1000), 0), \
                last_file_id, last_played_at + make_interval(secs => $3) \
           FROM watch_state WHERE user_id = $2 AND round(position_secs * 1000) > 0 \
          ORDER BY last_played_at, id",
        vec![
            link.into(),
            user_id.into(),
            POSITION_INTERVAL.as_seconds_f64().into(),
        ],
    ))
    .await?;
    for (column, _, titles) in named_titles() {
        txn.execute_raw(statement(
            format!(
                "INSERT INTO stacks_asked_titles (link_id, {column}, named) \
                 SELECT $1, t.{column}, t.named FROM ({titles}) AS t"
            ),
            vec![link.into()],
        ))
        .await?;
    }
    Ok(())
}

/// Makes what is stored about `from` be about `to`, which the caller has merged
/// its watched state into. Of a title changed as both, the later change counts,
/// and of two positions that wait, the later is kept.
/// `to` is asked for again for each user with a state of it: Stacks may never
/// have heard of what they watched as `from`.
pub(crate) async fn carry_sync<C: ConnectionTrait>(
    txn: &C,
    from: WatchTarget,
    to: WatchTarget,
) -> Result<(), DbErr> {
    let column = key_column(from);
    let (_, _, show_id) = target_columns(to);
    txn.execute_raw(statement(
        format!("UPDATE stacks_outbox SET {column} = $2, show_id = $3 WHERE {column} = $1"),
        vec![key(from).into(), key(to).into(), show_id.into()],
    ))
    .await?;
    txn.execute_raw(statement(
        format!(
            "DELETE FROM stacks_outbox AS older USING stacks_outbox AS newer \
              WHERE older.{column} = $1 AND newer.{column} = $1 \
                AND older.link_id = newer.link_id AND older.is_progress AND newer.is_progress \
                AND older.at < newer.at"
        ),
        vec![key(to).into()],
    ))
    .await?;
    // `greatest` passes over what is NULL.
    txn.execute_raw(statement(
        format!(
            "WITH gone AS (DELETE FROM stacks_title_changes WHERE {column} = $1 \
                           RETURNING link_id, changed_at, cleared_at) \
             INSERT INTO stacks_title_changes AS kept \
                         (link_id, changed_at, cleared_at, {column}) \
             SELECT link_id, changed_at, cleared_at, $2 FROM gone \
             ON CONFLICT (link_id, {column}) DO UPDATE \
               SET changed_at = greatest(kept.changed_at, excluded.changed_at), \
                   cleared_at = greatest(kept.cleared_at, excluded.cleared_at)"
        ),
        vec![key(from).into(), key(to).into()],
    ))
    .await?;
    txn.execute_raw(statement(
        format!(
            "DELETE FROM stacks_asked_titles WHERE {column} = $1 AND link_id IN \
               (SELECT l.id FROM stacks_links AS l \
                  JOIN watch_state AS w ON w.user_id = l.user_id WHERE w.{column} = $1)"
        ),
        vec![key(to).into()],
    ))
    .await?;
    Ok(())
}

/// The movies, and the episodes, that have any external id: their key column,
/// their show and a query for both and `named`, which spells every id a title
/// can be found by. An episode is also named by its place in the show.
fn named_titles() -> [(&'static str, &'static str, String); 2] {
    let ids = |t: &str| {
        ["tmdb_id", "imdb_id", "tvdb_id", "anilist_id", "pinned_ref"]
            .map(|column| format!("{t}.{column}"))
    };
    let (movie, show) = (ids("m"), ids("s"));
    [
        (
            "movie_id",
            "NULL::uuid",
            format!(
                "SELECT m.id AS movie_id, concat_ws('|', {}) AS named \
                   FROM movies AS m WHERE num_nonnulls({}) > 0",
                movie
                    .each_ref()
                    .map(|id| format!("coalesce({id}::text, '')"))
                    .join(", "),
                movie.join(", "),
            ),
        ),
        (
            "episode_id",
            "t.show_id",
            format!(
                "SELECT e.id AS episode_id, s.id AS show_id, \
                        concat_ws('|', {}, n.season_number, e.episode_number) AS named \
                   FROM episodes AS e JOIN seasons AS n ON n.id = e.season_id \
                   JOIN shows AS s ON s.id = n.show_id WHERE num_nonnulls({}) > 0",
                show.each_ref()
                    .map(|id| format!("coalesce({id}::text, '')"))
                    .join(", "),
                show.join(", "),
            ),
        ),
    ]
}

fn to_i32(count: u32) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

fn to_u32(count: i32) -> u32 {
    u32::try_from(count).unwrap_or(0)
}

/// The title that a row's columns name.
fn target_of(
    movie_id: Option<Uuid>,
    episode_id: Option<Uuid>,
    show_id: Option<Uuid>,
) -> Result<WatchTarget, DbErr> {
    match (movie_id, episode_id, show_id) {
        (Some(movie_id), None, None) => Ok(WatchTarget::Movie { movie_id }),
        (None, Some(episode_id), Some(show_id)) => Ok(WatchTarget::Episode {
            episode_id,
            show_id,
        }),
        _ => Err(DbErr::Custom(
            "a row names neither one movie nor one episode of a show".to_owned(),
        )),
    }
}

fn waiting_of(row: beam_entity::stacks_outbox::Model) -> Result<WaitingChange, DbErr> {
    let beam_entity::stacks_outbox::Model {
        seq: _,
        id,
        link_id: _,
        movie_id,
        episode_id,
        show_id,
        at,
        is_play,
        watched_at,
        by_hand,
        plays,
        is_progress,
        position_ms,
        duration_ms,
        file_id,
        not_before: _,
    } = row;
    let change = if is_progress {
        let ms = |ms: i64| u64::try_from(ms).unwrap_or(0);
        WatchChange::Progress(position_ms.map(|position_ms| WatchPosition {
            file_id,
            position_ms: ms(position_ms),
            duration_ms: duration_ms.map(ms),
        }))
    } else if is_play {
        WatchChange::Play {
            watched_at: watched_at.map(Into::into),
            by_hand,
            plays: plays.map(to_u32),
        }
    } else {
        WatchChange::Unwatched
    };
    Ok(WaitingChange {
        id,
        target: target_of(movie_id, episode_id, show_id)?,
        at: at.into(),
        change,
    })
}

/// An active link, whose user is locked.
#[derive(Debug, FromQueryResult)]
struct Owned {
    id: Uuid,
    user_id: Uuid,
    linked_at: DateTimeWithTimeZone,
}

impl Owned {
    async fn lock<C: ConnectionTrait>(txn: &C, link: Uuid) -> Result<Option<Self>, DbErr> {
        Self::find_by_statement(statement(
            "SELECT l.id, l.user_id, l.linked_at FROM stacks_links AS l \
               JOIN users AS u ON u.id = l.user_id \
              WHERE l.id = $1 AND l.ended_at IS NULL FOR NO KEY UPDATE OF u",
            vec![link.into()],
        ))
        .one(txn)
        .await
    }

    /// Reads a title, lets `f` change it, and writes what it changed.
    async fn update<C: ConnectionTrait, T>(
        &self,
        txn: &C,
        target: WatchTarget,
        f: impl FnOnce(&mut SyncedTitle) -> T + Send,
    ) -> Result<T, DbErr> {
        let before = self.read(txn, target).await?;
        let mut after = before;
        let result = f(&mut after);
        for (when, before, after) in [
            (CHANGED_AT, before.changed_at, after.changed_at),
            (CLEARED_AT, before.cleared_at, after.cleared_at),
        ] {
            if let Some(at) = after.filter(|_| after != before) {
                note(txn, self.id, &[target], when, at).await?;
            }
        }
        if after.row != before.row {
            self.write(txn, target, after.row).await?;
        }
        Ok(result)
    }

    async fn read<C: ConnectionTrait>(
        &self,
        txn: &C,
        target: WatchTarget,
    ) -> Result<SyncedTitle, DbErr> {
        #[derive(Debug, FromQueryResult)]
        struct Row {
            position_secs: f64,
            completed: bool,
            play_count: i32,
            last_played_at: DateTimeWithTimeZone,
            duration_secs: Option<f64>,
            last_file_id: Option<Uuid>,
        }
        #[derive(Debug, Default, FromQueryResult)]
        struct Changed {
            changed_at: Option<DateTimeWithTimeZone>,
            cleared_at: Option<DateTimeWithTimeZone>,
        }

        let column = key_column(target);
        let row = Row::find_by_statement(statement(
            format!(
                "SELECT position_secs, completed, play_count, last_played_at, duration_secs, \
                        last_file_id FROM watch_state \
                 WHERE user_id = $1 AND {column} = $2 FOR UPDATE"
            ),
            vec![self.user_id.into(), key(target).into()],
        ))
        .one(txn)
        .await?;
        let Changed {
            changed_at,
            cleared_at,
        } = Changed::find_by_statement(statement(
            format!(
                "SELECT changed_at, cleared_at FROM stacks_title_changes \
                 WHERE link_id = $1 AND {column} = $2"
            ),
            vec![self.id.into(), key(target).into()],
        ))
        .one(txn)
        .await?
        .unwrap_or_default();
        Ok(SyncedTitle {
            row: row.map(
                |Row {
                     position_secs,
                     completed,
                     play_count,
                     last_played_at,
                     duration_secs,
                     last_file_id,
                 }| SyncedRow {
                    position_secs,
                    completed,
                    play_count: to_u32(play_count),
                    last_played_at: last_played_at.into(),
                    duration_secs,
                    last_file_id,
                },
            ),
            changed_at: changed_at.map(Into::into),
            cleared_at: cleared_at.map(Into::into),
        })
    }

    async fn write<C: ConnectionTrait>(
        &self,
        txn: &C,
        target: WatchTarget,
        row: Option<SyncedRow>,
    ) -> Result<(), DbErr> {
        let column = key_column(target);
        let Some(SyncedRow {
            position_secs,
            completed,
            play_count,
            last_played_at,
            duration_secs,
            last_file_id,
        }) = row
        else {
            txn.execute_raw(statement(
                format!("DELETE FROM watch_state WHERE user_id = $1 AND {column} = $2"),
                vec![self.user_id.into(), key(target).into()],
            ))
            .await?;
            return Ok(());
        };
        let (movie_id, episode_id, show_id) = target_columns(target);
        // Whoever writes a position has the user locked, so none was written
        // since this one was read.
        txn.execute_raw(statement(
            format!(
                "INSERT INTO watch_state (id, user_id, movie_id, episode_id, show_id, \
                                          position_secs, completed, play_count, last_played_at, \
                                          duration_secs, last_file_id) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
                 ON CONFLICT (user_id, {column}) DO UPDATE SET \
                   position_secs = excluded.position_secs, \
                   completed = excluded.completed, \
                   play_count = excluded.play_count, \
                   last_played_at = excluded.last_played_at, \
                   duration_secs = excluded.duration_secs, \
                   last_file_id = excluded.last_file_id"
            ),
            vec![
                Uuid::new_v4().into(),
                self.user_id.into(),
                movie_id.into(),
                episode_id.into(),
                show_id.into(),
                position_secs.into(),
                completed.into(),
                to_i32(play_count).into(),
                last_played_at.into(),
                duration_secs.into(),
                last_file_id.into(),
            ],
        ))
        .await?;
        Ok(())
    }
}

#[async_trait]
impl WatchSyncRepository for SqlWatchSyncRepository {
    async fn links(&self) -> Result<Vec<Uuid>, DbErr> {
        let links = Id::find_by_statement(statement(
            "SELECT id FROM stacks_links WHERE ended_at IS NULL ORDER BY linked_at, id",
            Vec::new(),
        ))
        .all(self.db.as_ref())
        .await?;
        Ok(links.into_iter().map(|link| link.id).collect())
    }

    async fn waiting(
        &self,
        link: Uuid,
        now: DateTime<Utc>,
        limit: u64,
    ) -> Result<Vec<WaitingChange>, DbErr> {
        use beam_entity::stacks_outbox::{Column, Entity};
        use sea_orm::{ColumnTrait, EntityTrait, ExprTrait, QueryFilter, QueryOrder, QuerySelect};

        let mut rows = Entity::find()
            .filter(Column::LinkId.eq(link))
            .filter(Column::NotBefore.is_null().or(Column::NotBefore.lte(now)))
            .order_by_asc(Column::Seq)
            .limit(limit)
            .all(self.db.as_ref())
            .await?;
        let positions = rows.iter().filter(|row| row.is_progress);
        let positions: Vec<Value> = positions.map(|row| row.id.into()).collect();
        if !positions.is_empty() {
            let txn = self.db.begin().await?;
            if Owned::lock(&txn, link).await?.is_none() {
                return Ok(Vec::new());
            }
            let sql = format!(
                "UPDATE stacks_outbox SET not_before = $1 WHERE id IN ({}) RETURNING id",
                placeholders(2, positions.len())
            );
            let values = std::iter::once((now + POSITION_INTERVAL).into());
            let held = Id::find_by_statement(statement(sql, values.chain(positions).collect()))
                .all(&txn)
                .await?;
            txn.commit().await?;
            // One that was replaced since is left to the one in its place.
            let held: HashSet<Uuid> = held.into_iter().map(|row| row.id).collect();
            rows.retain(|row| !row.is_progress || held.contains(&row.id));
        }
        rows.into_iter().map(waiting_of).collect()
    }

    async fn forget_waiting(&self, ids: &[Uuid]) -> Result<(), DbErr> {
        use beam_entity::stacks_outbox::{Column, Entity};
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        Entity::delete_many()
            .filter(Column::Id.is_in(ids.iter().copied()))
            .exec(self.db.as_ref())
            .await?;
        Ok(())
    }

    async fn postpone(&self, ids: &[Uuid]) -> Result<(), DbErr> {
        if ids.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "WITH gone AS (DELETE FROM stacks_outbox WHERE id IN ({}) \
                           RETURNING link_id, movie_id, episode_id) \
             DELETE FROM stacks_asked_titles AS a USING gone \
              WHERE a.link_id = gone.link_id \
                AND (a.movie_id = gone.movie_id OR a.episode_id = gone.episode_id)",
            placeholders(1, ids.len())
        );
        let ids = ids.iter().map(|id| Value::from(*id)).collect();
        self.db.execute_raw(statement(sql, ids)).await?;
        Ok(())
    }

    async fn receive(&self, link: Uuid, changes: Vec<ReceivedChange>) -> Result<bool, DbErr> {
        let txn = self.db.begin().await?;
        let Some(owned) = Owned::lock(&txn, link).await? else {
            return Ok(false);
        };
        for received in changes {
            let ReceivedChange {
                event_id,
                target,
                at,
                change,
            } = received;
            let seen = txn
                .execute_raw(statement(
                    "INSERT INTO stacks_seen_events (link_id, event_id) VALUES ($1, $2) \
                     ON CONFLICT DO NOTHING",
                    vec![link.into(), event_id.into()],
                ))
                .await?;
            let Some(target) = target.filter(|_| seen.rows_affected() == 1) else {
                continue;
            };
            owned
                .update(&txn, target, |title| title.receive(at, change))
                .await?;
        }
        txn.commit().await?;
        Ok(true)
    }

    async fn titles_to_ask(&self, link: Uuid, limit: u64) -> Result<Vec<TitleToAsk>, DbErr> {
        #[derive(Debug, FromQueryResult)]
        struct Named {
            movie_id: Option<Uuid>,
            episode_id: Option<Uuid>,
            show_id: Option<Uuid>,
            named: String,
        }

        let mut titles = Vec::new();
        for (column, show, all) in named_titles() {
            let other = match column {
                "movie_id" => "episode_id",
                _ => "movie_id",
            };
            let left = limit.saturating_sub(titles.len() as u64);
            let sql = format!(
                "SELECT t.{column}, NULL::uuid AS {other}, {show} AS show_id, t.named \
                   FROM ({all}) AS t LEFT JOIN stacks_asked_titles AS a \
                     ON a.link_id = $1 AND a.{column} = t.{column} \
                  WHERE a.named IS DISTINCT FROM t.named LIMIT $2"
            );
            let left = i64::try_from(left).unwrap_or(i64::MAX);
            let found = Named::find_by_statement(statement(sql, vec![link.into(), left.into()]))
                .all(self.db.as_ref())
                .await?;
            for row in found {
                let Named {
                    movie_id,
                    episode_id,
                    show_id,
                    named,
                } = row;
                titles.push(TitleToAsk {
                    target: target_of(movie_id, episode_id, show_id)?,
                    named,
                });
            }
        }
        Ok(titles)
    }

    async fn settle(
        &self,
        link: Uuid,
        now: DateTime<Utc>,
        answers: Vec<TitleAnswer>,
    ) -> Result<(), DbErr> {
        let txn = self.db.begin().await?;
        let Some(owned) = Owned::lock(&txn, link).await? else {
            return Ok(());
        };
        let linked_at: DateTime<Utc> = owned.linked_at.into();
        for answer in answers {
            let TitleAnswer {
                asked,
                state,
                position,
            } = answer;
            let TitleToAsk { target, named } = asked;
            let told = owned
                .update(&txn, target, |title| {
                    title.settle(state, position, linked_at)
                })
                .await?;
            for (at, change) in told {
                queue(&txn, link, &[target], at, change, now).await?;
            }
            let column = key_column(target);
            txn.execute_raw(statement(
                format!(
                    "INSERT INTO stacks_asked_titles (link_id, {column}, named) \
                     VALUES ($1, $2, $3) \
                     ON CONFLICT (link_id, {column}) DO UPDATE SET named = excluded.named"
                ),
                vec![link.into(), key(target).into(), named.into()],
            ))
            .await?;
        }
        txn.commit().await
    }
}
