//! What 0.2.0-rc.1, the first release, stores on a device, read back.
//!
//! Each file in `stored/` is a value as that build writes it. They are
//! permanent: a device still holds them long after the code that wrote them is
//! gone. When a stored type changes, add the new form beside the old one and
//! keep both decoding -- never edit a file here to make a test pass.

use super::*;
use crate::download::{
    DownloadPart, DownloadPlan, DownloadState, DownloadSubtitle, StoredDownload,
};
use crate::progress::RecordedPosition;
use crate::servers::ServerRecord;
use std::fmt::Debug;

const FILE: &str = "c1c1c1c1-0000-4000-8000-000000000001";
const SIDECAR: &str = "5d5d5d5d-0000-4000-8000-000000000002";
const STORED_AT: i64 = 1_767_225_600;

/// `raw` decodes to `value`, and `value` is still written as `raw`: the
/// second half is what says the file is the format in use, not a guess at it.
fn assert_stored_as<T>(raw: &str, value: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + Debug,
{
    assert_eq!(&serde_json::from_str::<T>(raw).expect("decodes"), value);
    assert_eq!(
        serde_json::to_value(value).expect("encodes"),
        serde_json::from_str::<serde_json::Value>(raw).expect("JSON"),
    );
}

#[test]
fn a_stored_server_reads_back() {
    assert_stored_as(
        include_str!("stored/server_record.json"),
        &ServerRecord {
            id: "https://beam.local:8000".to_owned(),
            display_name: "Home".to_owned(),
            base_url: "https://beam.local:8000".to_owned(),
            added_at_unix: STORED_AT,
            trusted_fingerprints: vec!["AA:BB:CC".to_owned()],
            client_certificate_alias: None,
            client_certificate_schemes: Vec::new(),
        },
    );
}

/// The form a server takes once a client certificate is chosen for it.
#[test]
fn a_stored_server_with_a_client_certificate_reads_back() {
    use crate::ports::platform_tls::ClientKeyScheme;

    assert_stored_as(
        include_str!("stored/server_record_client_certificate.json"),
        &ServerRecord {
            id: "https://beam.local:8000".to_owned(),
            display_name: "Home".to_owned(),
            base_url: "https://beam.local:8000".to_owned(),
            added_at_unix: STORED_AT,
            trusted_fingerprints: Vec::new(),
            client_certificate_alias: Some("Ada's phone".to_owned()),
            client_certificate_schemes: vec![
                ClientKeyScheme::EcdsaP256Sha256,
                ClientKeyScheme::EcdsaP384Sha384,
                ClientKeyScheme::RsaPssSha256,
                ClientKeyScheme::RsaPssSha384,
                ClientKeyScheme::RsaPssSha512,
                ClientKeyScheme::RsaPkcs1Sha256,
                ClientKeyScheme::RsaPkcs1Sha384,
                ClientKeyScheme::RsaPkcs1Sha512,
            ],
        },
    );
}

#[test]
fn a_stored_identity_reads_back() {
    assert_stored_as(
        include_str!("stored/identity.json"),
        &StoredIdentity {
            id: "00000000-0000-0000-0000-0000000000a1".to_owned(),
            display_name: "Ada".to_owned(),
            email: Some("ada@example.test".to_owned()),
            is_admin: true,
            avatar_url: None,
        },
    );
}

/// First stored by the release after 0.2.0-rc.1, and only while the browser is
/// out: an app update in that minute must not cost the user their sign-in.
#[test]
fn a_stored_browser_login_reads_back() {
    assert_stored_as(
        include_str!("stored/browser_login.json"),
        &crate::ffi::browser_login::PendingBrowserLogin {
            server_id: "https://beam.local:8000".to_owned(),
            verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".to_owned(),
        },
    );
}

#[test]
fn a_stored_download_reads_back() {
    let raw = include_str!("stored/downloads.json");
    let list: Vec<StoredDownload> = serde_json::from_str(raw).expect("decodes");
    let download = &list[0];

    assert_eq!(download.title, "Arrival");
    assert_eq!(download.subtitle.as_deref(), Some("Director's cut"));
    assert_eq!(download.queued_at_unix, STORED_AT);
    assert_eq!(
        download.plan,
        DownloadPlan {
            server_id: "https://beam.local:8000".to_owned(),
            title_id: Some(MEDIA_ID.to_owned()),
            file_id: FILE.to_owned(),
            episode_id: None,
            parts: vec![DownloadPart {
                file_id: FILE.to_owned(),
                part_number: Some(1),
                download_url: format!("https://beam.local:8000/v1/files/{FILE}/download"),
                size_bytes: Some(3000),
                duration_secs: Some(3000.5),
            }],
            subtitles: vec![DownloadSubtitle {
                sidecar_id: SIDECAR.to_owned(),
                part_file_id: FILE.to_owned(),
                url: format!("https://beam.local:8000/v1/files/{FILE}/subtitles/{SIDECAR}"),
                codec: "subrip".to_owned(),
                language: Some("spa".to_owned()),
                title: None,
                is_default: false,
                is_forced: true,
                is_hearing_impaired: false,
            }],
        }
    );
    assert_stored_as(raw, &list);
}

/// A state the engine was in when the app was last closed, by the spelling it
/// is stored under.
#[test]
fn every_stored_download_state_reads_back() {
    for (spelling, state) in [
        ("queued", DownloadState::Queued),
        ("downloading", DownloadState::Downloading),
        ("paused", DownloadState::Paused),
        ("waiting_for_network", DownloadState::WaitingForNetwork),
        ("completed", DownloadState::Completed),
        ("failed", DownloadState::Failed),
    ] {
        assert_stored_as(&format!("\"{spelling}\""), &state);
    }
}

#[test]
fn stored_playback_positions_read_back() {
    assert_stored_as(
        include_str!("stored/progress_queue.json"),
        &vec![QueuedProgress {
            file_id: FILE.to_owned(),
            position_secs: 61.5,
            duration_secs: Some(3000.5),
            captured_at_unix: STORED_AT,
            attempts: 2,
            rejections: 1,
            not_before_unix: STORED_AT + 4,
        }],
    );
    assert_stored_as(
        include_str!("stored/progress_last.json"),
        &vec![RecordedPosition {
            file_id: FILE.to_owned(),
            position_secs: 61.5,
            duration_secs: None,
            captured_at_unix: STORED_AT,
        }],
    );
}

/// The keys those values are stored under, as a device that stored them holds
/// them: a cold start restores the server, signed in.
#[tokio::test]
async fn a_device_that_stored_them_restores_signed_in() {
    let id = "https://beam.local:8000";
    let storage = Arc::new(InMemoryKeyValueStore::new());
    for (key, value) in [
        (
            format!("servers/{id}"),
            include_str!("stored/server_record.json"),
        ),
        ("active_server".to_owned(), id),
        (
            format!("downloads/{id}"),
            include_str!("stored/downloads.json"),
        ),
    ] {
        storage.put(key, value.to_owned()).await.expect("stored");
    }
    for (key, value) in [
        (format!("session/{id}"), "opaque"),
        (
            format!("identity/{id}"),
            include_str!("stored/identity.json"),
        ),
    ] {
        storage
            .put_secret(key, value.to_owned())
            .await
            .expect("stored");
    }

    let client = BeamClient::new(storage as Arc<dyn KeyValueStore>);
    let servers = client.restore().await.expect("restored");

    assert_eq!(servers.len(), 1);
    assert!(servers[0].is_active);
    let SessionState::Authenticated { user } = &servers[0].state else {
        panic!("{:?}", servers[0].state);
    };
    assert_eq!(user.display_name, "Ada");
    let downloads = client.downloads().await.expect("listed");
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0].title, "Arrival");
}
