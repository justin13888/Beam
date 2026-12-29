//! Measuring the link to a server, and choosing a version by it.

use super::playback::{TWO_H264_SOURCES, client_answering_sources};
use super::*;
use crate::capability::QualityPolicy;
use crate::clock::TestClock;

/// A server whose probe arrives in pieces, each after some milliseconds.
#[derive(Debug)]
struct ProbeBackend {
    clock: Arc<TestClock>,
    pieces: Vec<(u64, usize)>,
    /// Whether it says nothing more, rather than ending, after the last.
    hangs: bool,
    asked: std::sync::atomic::AtomicUsize,
    /// How many bytes each request was for.
    sizes: std::sync::Mutex<Vec<usize>>,
}

/// The body of a [`ProbeBackend`]'s answer.
struct Pieces {
    clock: Arc<TestClock>,
    left: std::collections::VecDeque<(u64, usize)>,
    hangs: bool,
}

impl http_body::Body for Pieces {
    type Data = &'static [u8];
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        static ZEROS: [u8; 1 << 20] = [0; 1 << 20];
        let Some((after_ms, bytes)) = self.left.pop_front() else {
            return if self.hangs {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(None)
            };
        };
        self.clock.advance_ms(after_ms);
        std::task::Poll::Ready(Some(Ok(http_body::Frame::data(&ZEROS[..bytes]))))
    }
}

impl crate::api::HttpBackend for ProbeBackend {
    fn execute(
        &self,
        request: ::http::Request<crate::api::HttpBody>,
    ) -> crate::api::ExecuteFuture<'_> {
        assert_eq!(request.uri().path(), "/v1/link-probe");
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let query = request.uri().query().unwrap_or_default();
        let size = query.strip_prefix("bytes=").expect("a size").parse();
        self.sizes
            .lock()
            .expect("sizes")
            .push(size.expect("a number"));
        let body = Pieces {
            clock: Arc::clone(&self.clock),
            left: self.pieces.iter().copied().collect(),
            hangs: self.hangs,
        };
        Box::pin(async move {
            Ok(::http::Response::builder()
                .status(200)
                .header("content-type", "application/octet-stream")
                .body(crate::api::HttpBody::wrap(body))
                .expect("a canned response is well-formed"))
        })
    }
}

/// A signed-in client whose server sends a probe as `pieces`.
async fn client_probing(
    pieces: Vec<(u64, usize)>,
    hangs: bool,
) -> (Arc<BeamClient>, Arc<TestClock>, Arc<ProbeBackend>) {
    let (client, id, _storage, clock) = clocked_client().await;
    let backend = Arc::new(ProbeBackend {
        clock: Arc::clone(&clock),
        pieces,
        hangs,
        asked: std::sync::atomic::AtomicUsize::new(0),
        sizes: std::sync::Mutex::default(),
    });
    client
        .use_transport(
            &id,
            Arc::clone(&backend) as Arc<dyn crate::api::HttpBackend>,
        )
        .expect("registered");
    (client, clock, backend)
}

#[tokio::test]
async fn the_link_is_measured_once_for_each_network_and_again_when_that_is_old() {
    // A slow start, then 125 kB each 100 ms: 10 Mbit/s.
    let mut pieces = vec![(300, 1_000), (100, 20_000)];
    pieces.extend([(100, 125_000); 10]);
    let (client, clock, backend) = client_probing(pieces, false).await;
    let asked = || backend.asked.load(std::sync::atomic::Ordering::SeqCst);

    assert_eq!(client.link_speed("wifi".to_owned(), false).await, None);
    assert_eq!(asked(), 0, "a metered connection is not spent on a guess");

    let ten = Some(10_000_000);
    assert_eq!(client.link_speed("wifi".to_owned(), true).await, ten);
    assert_eq!(client.link_speed("wifi".to_owned(), false).await, ten);
    assert_eq!(client.link_speed("wifi".to_owned(), true).await, ten);
    assert_eq!(asked(), 1);
    assert_eq!(client.link_speed("mobile".to_owned(), true).await, ten);
    assert_eq!(asked(), 2, "another network is another link");

    clock.advance_secs(600);
    assert_eq!(client.link_speed("wifi".to_owned(), false).await, None);
    let playing = |network: &str| client.link_speed_while_playing(network.to_owned());
    assert_eq!(playing("wifi"), ten, "the film it was measured for goes on");
    assert_eq!(playing("hotel"), None);
    assert_eq!(asked(), 2, "and nothing is measured during it");
    assert_eq!(client.link_speed("wifi".to_owned(), true).await, ten);
    assert_eq!(asked(), 3);
}

/// A slow link is timed by the least, which is all that is then in the film's
/// way. On a fast one that is over too soon to tell.
#[tokio::test]
async fn a_probe_grows_until_it_takes_long_enough_to_time() {
    let (client, _, backend) = client_probing(vec![(1, 100_000), (399, 100_000)], false).await;
    assert_eq!(
        client.link_speed("wifi".to_owned(), true).await,
        Some(2_005_012)
    );
    let sizes = backend.sizes.lock().expect("sizes").clone();
    assert!(sizes.is_sorted_by(|one, next| one < next), "{sizes:?}");
    assert_eq!(sizes.len(), 3);
    assert!(sizes.iter().sum::<usize>() <= 4 * 1024 * 1024);

    let (client, _, backend) = client_probing(vec![(1, 100_000), (400, 100_000)], false).await;
    assert_eq!(
        client.link_speed("wifi".to_owned(), true).await,
        Some(2_000_000)
    );
    assert_eq!(*backend.sizes.lock().expect("sizes"), [sizes[0]]);
}

/// Waiting for the last byte would hold up the first play by as long as the
/// link is slow.
#[tokio::test(start_paused = true)]
async fn a_probe_that_does_not_end_is_judged_by_what_arrived() {
    let (client, _, _) = client_probing(vec![(100, 1_000), (1_000, 125_000)], true).await;
    let began = tokio::time::Instant::now();
    assert_eq!(
        client.link_speed("wifi".to_owned(), true).await,
        Some(1_000_000)
    );
    assert_eq!(began.elapsed(), std::time::Duration::from_millis(2_500));
}

#[tokio::test]
async fn a_link_that_cannot_be_measured_is_unknown_and_asked_about_again() {
    let (client, backend) = client_answering_in_turn(vec![
        (429, "application/problem+json", "{}"),
        (429, "application/problem+json", "{}"),
    ])
    .await;
    for _ in 0..2 {
        assert_eq!(client.link_speed("wifi".to_owned(), true).await, None);
    }
    assert_eq!(backend.recorded().len(), 2, "a refusal is not remembered");
}

#[tokio::test]
async fn a_server_is_reachable_when_it_answers_anything_at_all() {
    let (unwell, _) = client_answering(503, "{}").await;
    assert!(unwell.is_server_reachable().await);

    let (gone, id, _storage, _clock) = clocked_client().await;
    gone.use_transport(&id, Arc::new(CannedBackend::unreachable()))
        .expect("registered");
    assert!(!gone.is_server_reachable().await);
}

/// The link's speed reaches the choice, and what each version needs reaches
/// the picker.
#[tokio::test]
async fn a_slow_link_starts_the_version_it_carries() {
    let client = client_answering_sources(TWO_H264_SOURCES).await;
    client.set_device_profile(
        crate::capability::builders::DeviceProfileBuilder::phone_h264_hevc().build(),
    );
    let sources = client
        .media_sources(MEDIA_ID.to_owned())
        .await
        .expect("listed");
    let [heavy, light] = {
        let mut needs: Vec<_> = sources
            .iter()
            .map(|source| (source.required_bps.expect("known"), source.file_id.clone()))
            .collect();
        needs.sort();
        needs.reverse();
        <[_; 2]>::try_from(needs).expect("two versions")
    };
    for (link_bps, expected) in [
        (None, &heavy),
        (Some(heavy.0), &heavy),
        (Some(light.0), &light),
    ] {
        let chosen = client
            .select_playback_source(MEDIA_ID.to_owned(), QualityPolicy::Highest, link_bps)
            .await
            .expect("chosen");
        assert_eq!(chosen.source.file_id, expected.1, "{link_bps:?}");
    }
}
