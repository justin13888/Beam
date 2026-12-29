use super::*;

use std::num::NonZeroU32;

use beam_domain::models::title_report::{NewTitleReport, TitleReportPosition, TitleReportReason};
use beam_domain::models::watch_state::TitleRef;
use beam_domain::repositories::TitleReportRepository;
use beam_domain::services::RealClock;

use crate::repositories::SqlTitleReportRepository;

fn repository(db: &Arc<DatabaseConnection>) -> SqlTitleReportRepository {
    SqlTitleReportRepository::with_clock(db.clone(), Arc::new(RealClock))
}

/// Each kind of title conflicts on its own unique index, and filing again
/// touches only the note and the time.
#[tokio::test]
async fn filing_upserts_on_the_users_report_of_that_title_and_reason() {
    for (title, column) in [
        (TitleRef::Movie(Uuid::from_u128(7)), "movie_id"),
        (TitleRef::Show(Uuid::from_u128(7)), "show_id"),
    ] {
        let db = connection(empty_mock());
        let repo = repository(&db);
        repo.file(NewTitleReport {
            user_id: Uuid::from_u128(1),
            title,
            reason: TitleReportReason::WrongTitle,
            note: Some("the 2024 film".to_string()),
        })
        .await
        .unwrap();
        drop(repo);

        let sql = statements(db);
        assert_eq!(sql.len(), 1, "{sql:?}");
        assert_contains(
            &sql[0],
            &format!(
                r#"ON CONFLICT ("user_id", "{column}", "reason") DO UPDATE SET "note" = "excluded"."note", "reported_at" = "excluded"."reported_at""#
            ),
        );
        assert_bound(&sql[0], "wrong_title");
        assert_bound(&sql[0], "the 2024 film");
    }
}

#[tokio::test]
async fn a_page_seeks_past_its_position_last_filed_first() {
    let db = connection(empty_mock());
    let repo = repository(&db);
    let after = TitleReportPosition {
        reported_at: chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        id: Uuid::from_u128(9),
    };
    repo.list(Some(after), NonZeroU32::new(21).unwrap())
        .await
        .unwrap();
    drop(repo);

    let sql = statements(db);
    for part in [
        r#""reported_at" < $1"#,
        r#""reported_at" = $2"#,
        r#""id" < $3"#,
        r#"ORDER BY "title_reports"."reported_at" DESC, "title_reports"."id" DESC"#,
    ] {
        assert_contains(&sql[0], part);
    }
    assert_bound(&sql[0], "21");
}

/// A row the table's checks should have refused is an error, never a report of
/// another title or for another reason.
#[tokio::test]
async fn a_row_of_no_one_title_or_an_unknown_reason_is_an_error() {
    let id = |n| Some(Uuid::from_u128(n));
    let stored = |movie: Option<Uuid>, show: Option<Uuid>, reason: &str| {
        vec![row([
            ("id", Value::from(Uuid::from_u128(1))),
            ("user_id", Value::from(Uuid::from_u128(2))),
            ("movie_id", Value::from(movie)),
            ("show_id", Value::from(show)),
            ("reason", Value::from(reason.to_string())),
            ("note", Value::from(None::<String>)),
            (
                "reported_at",
                Value::from(chrono::DateTime::parse_from_rfc3339("2026-12-29T00:00:00Z").unwrap()),
            ),
        ])]
    };
    let db = connection(
        MockDatabase::new(DbBackend::Postgres).append_query_results([
            stored(None, id(4), "audio_or_subtitles"),
            stored(id(3), id(4), "other"),
            stored(None, None, "other"),
            stored(id(3), None, "dull"),
        ]),
    );
    let repo = repository(&db);
    let one = NonZeroU32::MIN;

    let read = repo.list(None, one).await.unwrap().remove(0);
    assert_eq!(read.title, TitleRef::Show(Uuid::from_u128(4)));
    assert_eq!(read.reason, TitleReportReason::AudioOrSubtitles);
    for why in ["two titles", "no title", "an unknown reason"] {
        assert!(repo.list(None, one).await.is_err(), "{why}");
    }
}
