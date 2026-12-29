use super::*;
use beam_domain::models::admin_log::{AdminLogCategory, AdminLogLevel};
use beam_domain::repositories::admin_log::{AdminLogFilter, AdminLogRepository};

use crate::repositories::SqlAdminLogRepository;

#[tokio::test]
async fn list_orders_newest_first_and_paginates() {
    let db = connection(empty_mock());
    let repo = SqlAdminLogRepository::new(db.clone());
    let _ = repo.list(20, 40).await;
    drop(repo);

    let sql = statements(db);
    assert_contains(&sql[0], r#"ORDER BY "admin_logs"."created_at" DESC"#);
    // The limit and the offset each bind their own number: one bound to
    // the other's placeholder would page by the wrong amount.
    assert_contains(&sql[0], "LIMIT $1 OFFSET $2");
    let values = bound_values(&sql[0]);
    assert_eq!(values.len(), 2, "{values:?}");
    assert!(values[0].contains("20"), "the limit binds 20: {values:?}");
    assert!(values[1].contains("40"), "the offset binds 40: {values:?}");
}

/// The page and the count read under one filter, so a total never counts
/// entries its pages leave out.
#[tokio::test]
async fn a_filter_narrows_the_page_and_the_count_alike() {
    let db = connection(empty_mock());
    let repo = SqlAdminLogRepository::new(db.clone());
    let filter = AdminLogFilter {
        level: Some(AdminLogLevel::Error),
        category: Some(AdminLogCategory::LibraryScan),
    };
    let _ = repo.list_matching(&filter, 10, 0).await;
    let _ = repo.count_matching(&filter).await;
    drop(repo);

    let sql = statements(db);
    assert_eq!(sql.len(), 2);
    for statement in &sql {
        assert_filters(statement, "admin_logs", "level", "=");
        assert_filters(statement, "admin_logs", "category", "=");
        assert_contains(statement, " AND ");
        let values = bound_values(statement);
        assert!(values[0].contains("error"), "the level: {values:?}");
        assert!(
            values[1].contains("library_scan"),
            "the category: {values:?}"
        );
    }
    assert_contains(&sql[0], r#"ORDER BY "admin_logs"."created_at" DESC"#);
}

/// A field left unset adds no condition of its own.
#[tokio::test]
async fn an_unset_filter_field_is_not_filtered_on() {
    let db = connection(empty_mock());
    let repo = SqlAdminLogRepository::new(db.clone());
    let _ = repo.list(10, 0).await;
    let _ = repo.list_by_category(AdminLogCategory::Auth, 10, 0).await;
    drop(repo);

    let sql = statements(db);
    assert!(!sql[0].sql.contains("\"level\" ="), "{}", sql[0].sql);
    assert!(!sql[0].sql.contains("\"category\" ="), "{}", sql[0].sql);
    assert!(!sql[1].sql.contains("\"level\" ="), "{}", sql[1].sql);
    assert_filters(&sql[1], "admin_logs", "category", "=");
}
