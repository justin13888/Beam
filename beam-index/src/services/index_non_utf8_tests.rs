//! Names that are not valid UTF-8 (issue #541).
//!
//! A Unix filename is bytes. Each file below is named with an invalid byte
//! in a real `TempDir`, and two of them differ only in that byte: a lossy
//! path would give them one name and match neither file on disk.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::*;

/// `name`, as raw bytes, under the library root, holding `content`.
fn write_raw(h: &Harness, name: &[u8], content: &str) -> PathBuf {
    let path = h.root.join(OsStr::from_bytes(name));
    std::fs::write(&path, content).unwrap();
    path
}

/// A rescan of an unchanged library finds a file with a non-UTF-8 name as
/// it was -- not relinked, every time, to a row it never matches -- and two
/// names differing only in their invalid byte keep a row each.
#[tokio::test]
async fn a_name_that_is_not_utf8_is_unchanged_on_every_rescan() {
    let h = Harness::new().await;
    let ff = write_raw(&h, b"Heat \xff (1995).mkv", "heat ff");
    let fe = write_raw(&h, b"Heat \xfe (1995).mkv", "heat fe");

    let first = h.scan().await;
    assert_eq!((first.added, first.relinked), (2, 0));
    let (ff_row, fe_row) = (h.present(&ff).await, h.present(&fe).await);
    assert_ne!(ff_row.id, fe_row.id, "two names are two rows");
    let probes = h.probes();

    for _ in 0..2 {
        let rescan = h.scan().await;
        assert_eq!(
            (
                rescan.unchanged,
                rescan.added,
                rescan.relinked,
                rescan.marked_missing
            ),
            (2, 0, 0, 0),
            "{rescan:?}"
        );
    }
    assert_eq!(h.present(&ff).await.id, ff_row.id);
    assert_eq!(h.present(&fe).await.id, fe_row.id);
    assert_eq!(h.row_count().await, 2);
    assert_eq!(h.probes(), probes, "an unchanged file is not probed again");
    assert!(h.move_logs().await.is_empty(), "nothing moved");
}

/// The watcher finds a non-UTF-8 name's row by its exact path: an event for
/// the unchanged file leaves the row as it is, and its removal marks that
/// row -- and not its near-namesake's -- missing.
#[tokio::test]
async fn a_watcher_event_for_a_name_that_is_not_utf8_reaches_its_own_row() {
    let h = Harness::new().await;
    let ff = write_raw(&h, b"Heat \xff (1995).mkv", "heat ff");
    let fe = write_raw(&h, b"Heat \xfe (1995).mkv", "heat fe");
    h.scan().await;
    let (ff_row, fe_row) = (h.present(&ff).await, h.present(&fe).await);
    let probes = h.probes();

    assert!(matches!(
        h.reconcile(&ff, FsEventKind::Modified).await,
        ReconcileOutcome::Done
    ));
    assert_eq!(h.present(&ff).await.id, ff_row.id);
    assert_eq!(h.row_count().await, 2);
    assert_eq!(h.probes(), probes, "an unchanged file is not probed again");
    assert!(h.move_logs().await.is_empty(), "nothing moved");

    std::fs::remove_file(&ff).unwrap();
    h.reconcile(&ff, FsEventKind::Removed).await;
    let gone = h.row(&ff).await.expect("the row is kept, marked missing");
    assert_eq!(gone.id, ff_row.id);
    assert!(gone.missing_since.is_some(), "the removed file is missing");
    assert_eq!(h.present(&fe).await.id, fe_row.id, "its namesake is not");
}
