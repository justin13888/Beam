//! A title's sources, tracks and all (issue #189).
//!
//! One place builds a [`MediaSource`] from what the index holds -- the files,
//! their probed streams and the subtitle files beside them -- and one place
//! ranks a title's sources, so the detail route's `file_id` and the first
//! entry of `GET /v1/media/{id}/sources` are the same file by construction.
//!
//! A source is usually one file. The parts of a multi-part movie
//! (`Movie (2019) - CD1.avi`, `- CD2.avi`, issue #233) are one source that
//! plays them in order: the parts of one edition in one folder, stacked by
//! [`stack_parts`]. So are the stream files a DVD or Blu-ray folder rip's
//! main title plays (issue #234), which the indexer numbers as parts -- and
//! across the discs of a set of one film, disc by disc ([`stack_keys`]).

use std::path::Path;
use std::sync::Arc;

use sea_orm::DbErr;
use uuid::Uuid;

use beam_domain::models::chapter::{
    Chapter as StoredChapter, MarkerKind, PlaybackMarker as DomainMarker, ResolvedMarker,
    StoredMarker, resolve_markers,
};
use beam_domain::models::language_preferences::LanguagePreferences;
use beam_domain::models::sidecar::{SidecarSubtitle, SubtitleFormat};
use beam_domain::models::trickplay::TrickplayRecord;
use beam_domain::models::watch_state::WatchTarget;
use beam_domain::models::{Episode, MediaFile, MediaFileContent, MediaStream, StreamMetadata};
use beam_domain::repositories::{
    ChapterRepository, FileRepository, MarkerRepository, MediaStreamRepository, MovieRepository,
    SidecarSubtitleRepository, TrickplayRepository,
};
use beam_domain::utils::disc::{DiscKind, disc_stream_kind};
use beam_domain::utils::source_rank::{
    SourceRankKey, StackKey, rank_sources, stack_keys, stack_parts,
};
use beam_domain::utils::subtitle::is_text_subtitle_codec;
use beam_domain::utils::track_selection::{
    AudioCandidate, SubtitleCandidate, default_audio, default_subtitle,
};

use crate::models::{
    AudioTrack, Chapter, DiscStructure, EpisodeSpan, MediaSource, PlaybackMarker,
    PlaybackMarkerKind, SourcePart, SubtitleOrigin, SubtitleTrack, Trickplay, VideoTrack,
};
use crate::services::trickplay::current_layout;

/// The largest subtitle file Beam converts to WebVTT: 8 MiB, about a hundred
/// times a feature film's SubRip. A larger file is served as stored only, so
/// one request cannot make the server hold and rewrite an arbitrarily large
/// file.
pub const SUBTITLE_CONVERT_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// The path a sidecar subtitle is served from, as stored.
pub fn subtitle_path(file_id: Uuid, subtitle_id: Uuid) -> String {
    format!("/v1/files/{file_id}/subtitles/{subtitle_id}")
}

/// The path one trickplay sheet of a file is served from (issue #265).
pub fn trickplay_sheet_path(file_id: Uuid, sheet: u32) -> String {
    format!("/v1/files/{file_id}/trickplay/{sheet}")
}

/// The path a sidecar subtitle is served from as WebVTT.
pub fn subtitle_webvtt_path(file_id: Uuid, subtitle_id: Uuid) -> String {
    format!("{}/webvtt", subtitle_path(file_id, subtitle_id))
}

/// Whether Beam serves `sidecar` as WebVTT: a SubRip or WebVTT file no larger
/// than [`SUBTITLE_CONVERT_MAX_BYTES`]. ASS and SSA carry styling and
/// positioning WebVTT cannot express, so a client that reads them is handed
/// them as stored and one that cannot is not handed a lossy copy.
pub fn has_webvtt_rendition(format: SubtitleFormat, size_bytes: u64) -> bool {
    matches!(format, SubtitleFormat::Srt | SubtitleFormat::Vtt)
        && size_bytes <= SUBTITLE_CONVERT_MAX_BYTES
}

/// One file of a source, with its probed streams.
#[derive(Debug)]
struct PartFile {
    file: MediaFile,
    streams: Vec<MediaStream>,
}

impl PartFile {
    /// The part of a multi-part movie this file is, if it is one.
    fn part_number(&self) -> Option<u32> {
        match self.file.content {
            Some(MediaFileContent::Movie { part_number, .. }) => part_number,
            _ => None,
        }
    }
}

/// The files behind one source, ranked but not yet built: one whole file, or
/// the parts of a multi-part movie in the order they play. Never empty.
#[derive(Debug)]
struct RankedSource {
    edition: Option<String>,
    parts: Vec<PartFile>,
}

impl RankedSource {
    /// The file the source starts with.
    fn lead(&self) -> &PartFile {
        self.parts.first().expect("a source has at least one file")
    }

    /// Every part's size, together.
    fn size_bytes(&self) -> u64 {
        self.parts.iter().map(|part| part.file.size_bytes).sum()
    }

    /// Every part's duration, together, in seconds; `None` while any part's
    /// is unknown.
    fn duration_secs(&self) -> Option<f64> {
        self.parts
            .iter()
            .map(|part| part.file.duration.map(|d| d.as_secs_f64()))
            .sum()
    }

    fn rank_key(&self) -> SourceRankKey {
        let lead = self.lead();
        let video = lead
            .streams
            .iter()
            .find_map(|stream| match &stream.metadata {
                StreamMetadata::Video(video) => Some(video),
                _ => None,
            });
        SourceRankKey {
            is_default_edition: self.edition.is_none(),
            height: video.map_or(0, |video| video.height),
            video_bit_rate: video.and_then(|video| video.bit_rate).unwrap_or(0),
            size_bytes: self.size_bytes(),
            file_id: lead.file.id,
        }
    }
}

/// What a title's detail shows of its files: the primary source and how many
/// there are.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrimarySource {
    /// The primary source's first file.
    pub file_id: Option<Uuid>,
    /// The primary source's duration in seconds: every part's, together.
    pub duration_secs: Option<f64>,
    /// The last episode of the run the primary file holds, when it holds
    /// more than the one episode.
    pub last_episode_number: Option<u32>,
    pub source_count: u32,
}

/// What a [`SourceCatalog`] reads from.
#[derive(Debug, Clone)]
pub struct SourceRepositories {
    pub movies: Arc<dyn MovieRepository>,
    pub files: Arc<dyn FileRepository>,
    pub streams: Arc<dyn MediaStreamRepository>,
    pub sidecars: Arc<dyn SidecarSubtitleRepository>,
    /// Each file's chapters, and the markers read from them (issue #265).
    pub chapters: Arc<dyn ChapterRepository>,
    /// Each file's trickplay record (issue #265).
    pub trickplay: Arc<dyn TrickplayRepository>,
    /// The markers Beam keeps for each file, which override the ones its
    /// chapters name (issue #332).
    pub markers: Arc<dyn MarkerRepository>,
}

/// Reads a title's sources from the index.
#[derive(Debug)]
pub struct SourceCatalog {
    movies: Arc<dyn MovieRepository>,
    files: Arc<dyn FileRepository>,
    streams: Arc<dyn MediaStreamRepository>,
    sidecars: Arc<dyn SidecarSubtitleRepository>,
    chapters: Arc<dyn ChapterRepository>,
    trickplay: Arc<dyn TrickplayRepository>,
    markers: Arc<dyn MarkerRepository>,
}

impl SourceCatalog {
    pub fn new(repositories: SourceRepositories) -> Self {
        let SourceRepositories {
            movies,
            files,
            streams,
            sidecars,
            chapters,
            trickplay,
            markers,
        } = repositories;
        Self {
            movies,
            files,
            streams,
            sidecars,
            chapters,
            trickplay,
            markers,
        }
    }

    async fn part_file(&self, file: MediaFile) -> Result<PartFile, DbErr> {
        let streams = self.streams.find_by_file_id(file.id).await?;
        Ok(PartFile { file, streams })
    }

    /// Every source of the movie `movie_id`, in rank order: each present file
    /// of each edition, the parts of one edition in one folder stacked into
    /// one.
    async fn ranked_movie_sources(&self, movie_id: Uuid) -> Result<Vec<RankedSource>, DbErr> {
        let mut ranked = Vec::new();
        for entry in self.movies.find_entries_by_movie_id(movie_id).await? {
            let mut files = Vec::new();
            for file in self.files.find_by_movie_entry_id(entry.id).await? {
                files.push(self.part_file(file).await?);
            }
            // The entry is the edition, so only the folder -- or the set of
            // discs -- tells two stacks of one edition apart.
            let keys = {
                let paths: Vec<&Path> = files.iter().map(|part| part.file.path.as_path()).collect();
                stack_keys(&paths)
            };
            let keyed: Vec<(StackKey, PartFile)> = keys.into_iter().zip(files).collect();
            let stacks = stack_parts(keyed, |(key, part)| {
                part.part_number().map(|number| (key.clone(), number))
            });
            ranked.extend(stacks.into_iter().map(|parts| RankedSource {
                edition: entry.edition.clone(),
                parts: parts.into_iter().map(|(_, part)| part).collect(),
            }));
        }
        rank_sources(&mut ranked, RankedSource::rank_key);
        Ok(ranked)
    }

    /// Every present file of the episode `episode_id`, in rank order, each a
    /// source of its own. An episode has no editions and no parts.
    async fn ranked_episode_sources(&self, episode_id: Uuid) -> Result<Vec<RankedSource>, DbErr> {
        let mut ranked = Vec::new();
        for file in self.files.find_by_episode_id(episode_id).await? {
            ranked.push(RankedSource {
                edition: None,
                parts: vec![self.part_file(file).await?],
            });
        }
        rank_sources(&mut ranked, RankedSource::rank_key);
        Ok(ranked)
    }

    /// The movie's sources, the primary first.
    pub async fn movie_sources(&self, movie_id: Uuid) -> Result<Vec<MediaSource>, DbErr> {
        let ranked = self.ranked_movie_sources(movie_id).await?;
        self.build_all(ranked, None).await
    }

    /// The episode's sources, the primary first.
    pub async fn episode_sources(&self, episode: &Episode) -> Result<Vec<MediaSource>, DbErr> {
        let ranked = self.ranked_episode_sources(episode.id).await?;
        self.build_all(ranked, Some(episode.episode_number)).await
    }

    /// The movie's primary source and how many it has.
    pub async fn movie_primary(&self, movie_id: Uuid) -> Result<PrimarySource, DbErr> {
        Ok(primary(&self.ranked_movie_sources(movie_id).await?, None))
    }

    /// The episode's primary file and how many it has.
    pub async fn episode_primary(&self, episode: &Episode) -> Result<PrimarySource, DbErr> {
        Ok(primary(
            &self.ranked_episode_sources(episode.id).await?,
            Some(episode.episode_number),
        ))
    }

    /// Whether `file_id` plays the end of the movie's source it belongs to:
    /// a whole file does, and of a multi-part movie only the last part --
    /// the others end where the next one starts. A file in none of the
    /// movie's sources is taken as whole.
    pub async fn plays_movie_end(&self, movie_id: Uuid, file_id: Uuid) -> Result<bool, DbErr> {
        Ok(self
            .ranked_movie_sources(movie_id)
            .await?
            .iter()
            .find(|source| source.parts.iter().any(|part| part.file.id == file_id))
            .is_none_or(|source| {
                source
                    .parts
                    .last()
                    .is_some_and(|last| last.file.id == file_id)
            }))
    }

    /// The movie's present files, the primary first.
    pub async fn movie_files(&self, movie_id: Uuid) -> Result<Vec<PlayableFile>, DbErr> {
        Ok(playable(&self.ranked_movie_sources(movie_id).await?, None))
    }

    /// The episode's present files, the primary first.
    pub async fn episode_files(&self, episode: &Episode) -> Result<Vec<PlayableFile>, DbErr> {
        Ok(playable(
            &self.ranked_episode_sources(episode.id).await?,
            Some(episode.episode_number),
        ))
    }

    /// The title's sources, the primary first, each as the files it plays in
    /// order.
    pub async fn cuts(&self, target: WatchTarget) -> Result<Vec<Vec<PlayableFile>>, DbErr> {
        let ranked = match target {
            WatchTarget::Movie { movie_id } => self.ranked_movie_sources(movie_id).await?,
            WatchTarget::Episode { episode_id, .. } => {
                self.ranked_episode_sources(episode_id).await?
            }
        };
        let files = |source| playable(std::slice::from_ref(source), None);
        Ok(ranked.iter().map(files).collect())
    }

    async fn build_all(
        &self,
        ranked: Vec<RankedSource>,
        episode_number: Option<u32>,
    ) -> Result<Vec<MediaSource>, DbErr> {
        let mut sources = Vec::with_capacity(ranked.len());
        for (rank, source) in ranked.into_iter().enumerate() {
            let mut extras = Vec::with_capacity(source.parts.len());
            for part in &source.parts {
                let file_id = part.file.id;
                extras.push(PartExtras {
                    sidecars: self.sidecars.find_by_file_id(file_id).await?,
                    chapters: self.chapters.find_by_file_id(file_id).await?,
                    kept_markers: self.markers.find_by_file_id(file_id).await?,
                    trickplay: self.trickplay.find(file_id).await?,
                });
            }
            sources.push(build_source(source, rank == 0, episode_number, extras));
        }
        Ok(sources)
    }
}

/// One present file of a title, as continue-watching and history pick the
/// one to play.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayableFile {
    pub file_id: Uuid,
    /// This file's own duration: one part's, for a part of a multi-part
    /// movie, since a position is kept within the part it was reported in.
    pub duration_secs: Option<f64>,
    /// The file holds a run of episodes, so its duration is not one
    /// episode's.
    pub spans_episodes: bool,
}

impl PlayableFile {
    /// The file to play of `files` (primary first): `last` -- the one the
    /// viewer last played -- while it is still among them, else the primary.
    pub fn pick(files: &[Self], last: Option<Uuid>) -> Option<&Self> {
        last.and_then(|last| files.iter().find(|file| file.file_id == last))
            .or_else(|| files.first())
    }
}

/// Every file of every source, in rank order, a multi-part source's parts in
/// the order they play: the primary source's first file comes first, and a
/// viewer who stopped in part 2 is sent back to part 2.
fn playable(ranked: &[RankedSource], episode_number: Option<u32>) -> Vec<PlayableFile> {
    ranked
        .iter()
        .flat_map(|source| source.parts.iter())
        .map(|part| PlayableFile {
            file_id: part.file.id,
            duration_secs: part.file.duration.map(|d| d.as_secs_f64()),
            spans_episodes: episode_span(&part.file, episode_number).is_some(),
        })
        .collect()
}

fn primary(ranked: &[RankedSource], episode_number: Option<u32>) -> PrimarySource {
    let first = ranked.first();
    PrimarySource {
        file_id: first.map(|source| source.lead().file.id),
        duration_secs: first.and_then(RankedSource::duration_secs),
        last_episode_number: first
            .and_then(|source| episode_span(&source.lead().file, episode_number))
            .map(|span| span.last_episode_number),
        source_count: u32::try_from(ranked.len()).unwrap_or(u32::MAX),
    }
}

/// The run of episodes `file` holds when it is a file of the episode
/// numbered `episode_number` holding more than that one.
fn episode_span(file: &MediaFile, episode_number: Option<u32>) -> Option<EpisodeSpan> {
    let last = match file.content {
        Some(MediaFileContent::Episode {
            last_episode_number: Some(last),
            ..
        }) => last,
        _ => return None,
    };
    let first = episode_number?;
    (last > first).then_some(EpisodeSpan {
        first_episode_number: first,
        last_episode_number: last,
    })
}

/// The kind of disc a source's parts were all copied from (issue #234), read
/// from every part's path: the parts of a set of discs may come from a DVD
/// and a Blu-ray alike (decision D234-7), and a source that is not all of one
/// kind -- or not all disc files -- names none, rather than the kind of
/// whichever part happens to lead (decision D234-12).
fn disc_structure_of(parts: &[PartFile]) -> Option<DiscStructure> {
    let mut kinds = parts.iter().map(|part| disc_stream_kind(&part.file.path));
    let first = kinds.next()??;
    kinds
        .all(|kind| kind == Some(first))
        .then_some(match first {
            DiscKind::Dvd => DiscStructure::Dvd,
            DiscKind::BluRay => DiscStructure::BluRay,
        })
}

/// What a source shows of each of its files beyond the file and its
/// streams.
#[derive(Debug)]
struct PartExtras {
    /// The subtitle files beside it.
    sidecars: Vec<SidecarSubtitle>,
    /// Its chapters, by index.
    chapters: Vec<StoredChapter>,
    /// The markers Beam keeps for it.
    kept_markers: Vec<StoredMarker>,
    /// Its trickplay record, for whichever content it was made from.
    trickplay: Option<TrickplayRecord>,
}

/// A file's marker as the wire carries it.
pub fn wire_marker(marker: DomainMarker) -> PlaybackMarker {
    let DomainMarker {
        kind,
        start_ms,
        end_ms,
    } = marker;
    PlaybackMarker {
        kind: wire_marker_kind(kind),
        start_ms,
        end_ms,
    }
}

/// A marker kind as the wire names it.
pub fn wire_marker_kind(kind: MarkerKind) -> PlaybackMarkerKind {
    match kind {
        MarkerKind::Recap => PlaybackMarkerKind::Recap,
        MarkerKind::Intro => PlaybackMarkerKind::Intro,
        MarkerKind::Credits => PlaybackMarkerKind::Credits,
        MarkerKind::Preview => PlaybackMarkerKind::Preview,
    }
}

/// The chapters and markers of one file, as the wire carries them: each
/// marker the one Beam keeps for its kind, else the one a chapter names.
fn chapters_and_markers(
    chapters: &[StoredChapter],
    kept: &[StoredMarker],
) -> (Vec<Chapter>, Vec<PlaybackMarker>) {
    let markers = resolve_markers(chapters, kept)
        .into_iter()
        .map(|resolved| {
            let ResolvedMarker { marker, origin: _ } = resolved;
            wire_marker(marker)
        })
        .collect();
    let chapters = chapters
        .iter()
        .map(|chapter| Chapter {
            start_ms: chapter.start_ms,
            end_ms: chapter.end_ms,
            title: chapter.title.clone(),
        })
        .collect();
    (chapters, markers)
}

/// `file`'s trickplay as the wire carries it: its sheets' layout and where
/// to fetch each, when `record` was made from the file as it is now and gave
/// any.
fn trickplay_of(file: &MediaFile, record: Option<&TrickplayRecord>) -> Option<Trickplay> {
    let layout = current_layout(file, record)?;
    Some(Trickplay {
        interval_ms: layout.interval_ms,
        tile_width: layout.tile_width,
        tile_height: layout.tile_height,
        columns: layout.columns,
        rows: layout.rows,
        tile_count: layout.tile_count,
        sheet_urls: (0..layout.sheet_count())
            .map(|sheet| trickplay_sheet_path(file.id, sheet))
            .collect(),
    })
}

/// `extras` holds what each part shows beyond its file, in `ranked.parts`'
/// order.
fn build_source(
    ranked: RankedSource,
    is_primary: bool,
    episode_number: Option<u32>,
    extras: Vec<PartExtras>,
) -> MediaSource {
    let size_bytes = ranked.size_bytes();
    let duration_secs = ranked.duration_secs();
    let RankedSource { edition, parts } = ranked;
    let episode_span = parts
        .first()
        .and_then(|lead| episode_span(&lead.file, episode_number));
    let disc_structure = disc_structure_of(&parts);

    let mut lead = None;
    let mut source_parts = Vec::with_capacity(parts.len());
    for (part, extras) in parts.into_iter().zip(extras) {
        let part_number = part.part_number();
        let PartFile { file, streams } = part;
        let PartExtras {
            sidecars,
            chapters,
            kept_markers,
            trickplay,
        } = extras;
        let (chapters, markers) = chapters_and_markers(&chapters, &kept_markers);
        let trickplay = trickplay_of(&file, trickplay.as_ref());
        let MediaFile {
            id: file_id,
            size_bytes,
            mime_type,
            duration,
            container_format,
            ..
        } = file;
        let tracks = tracks(file_id, streams, sidecars);
        source_parts.push(SourcePart {
            file_id,
            part_number,
            size_bytes,
            duration_secs: duration.map(|d| d.as_secs_f64()),
            subtitle_tracks: tracks.subtitle.clone(),
            default_subtitle_track_index: None,
            chapters: chapters.clone(),
            markers: markers.clone(),
            trickplay: trickplay.clone(),
            stream_url: stream_path(file_id),
            download_url: download_path(file_id),
        });
        if lead.is_none() {
            lead = Some(Lead {
                file_id,
                mime_type,
                container_format,
                tracks,
                chapters,
                markers,
                trickplay,
            });
        }
    }
    let Lead {
        file_id,
        mime_type,
        container_format,
        tracks,
        chapters,
        markers,
        trickplay,
    } = lead.expect("a source has at least one file");
    let Tracks {
        video: video_tracks,
        audio: audio_tracks,
        subtitle: subtitle_tracks,
    } = tracks;

    MediaSource {
        file_id,
        is_primary,
        edition,
        episode_span,
        disc_structure,
        parts: source_parts,
        size_bytes,
        mime_type,
        container_format,
        duration_secs,
        video_tracks,
        audio_tracks,
        subtitle_tracks,
        default_audio_track_index: None,
        default_subtitle_track_index: None,
        chapters,
        markers,
        trickplay,
        stream_url: stream_path(file_id),
        download_url: download_path(file_id),
    }
}

/// What a source names of its first file.
struct Lead {
    file_id: Uuid,
    mime_type: Option<String>,
    container_format: Option<String>,
    tracks: Tracks,
    chapters: Vec<Chapter>,
    markers: Vec<PlaybackMarker>,
    trickplay: Option<Trickplay>,
}

/// Name, on each of `sources` and each of its parts, the audio and subtitle
/// track to start on for a viewer with `preferences` (issue #264).
///
/// Every part is started on a subtitle track beside the source's default
/// audio track: the parts of one source share their audio, read from the
/// first part, while each carries subtitle files of its own.
pub fn apply_language_preferences(preferences: &LanguagePreferences, sources: &mut [MediaSource]) {
    for source in sources {
        let audio: Vec<AudioCandidate<'_>> = source
            .audio_tracks
            .iter()
            .map(|track| AudioCandidate {
                language: track.language.as_deref(),
                is_default: track.is_default,
            })
            .collect();
        let audio_position = default_audio(preferences, &audio);
        let audio_language =
            audio_position.and_then(|position| source.audio_tracks[position].language.clone());

        let subtitle_index = |subtitles: &[SubtitleTrack]| {
            let candidates: Vec<SubtitleCandidate<'_>> = subtitles
                .iter()
                .map(|track| SubtitleCandidate {
                    language: track.language.as_deref(),
                    is_default: track.is_default,
                    is_forced: track.is_forced,
                    is_hearing_impaired: track.is_hearing_impaired,
                    is_text: track.is_text,
                })
                .collect();
            default_subtitle(preferences, audio_language.as_deref(), &candidates).map(list_index)
        };
        source.default_audio_track_index = audio_position.map(list_index);
        source.default_subtitle_track_index = subtitle_index(&source.subtitle_tracks);
        for part in &mut source.parts {
            part.default_subtitle_track_index = subtitle_index(&part.subtitle_tracks);
        }
    }
}

/// A position in a track list, as the wire carries it. A file holds far
/// fewer than `u32::MAX` streams, so the saturation is never reached.
fn list_index(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}

fn stream_path(file_id: Uuid) -> String {
    format!("/v1/files/{file_id}/stream")
}

fn download_path(file_id: Uuid) -> String {
    format!("/v1/files/{file_id}/download")
}

/// One file's tracks.
#[derive(Debug, Clone)]
struct Tracks {
    video: Vec<VideoTrack>,
    audio: Vec<AudioTrack>,
    subtitle: Vec<SubtitleTrack>,
}

/// The tracks of the file `file_id`: its own streams by stream index, then
/// the subtitle files beside it.
fn tracks(file_id: Uuid, streams: Vec<MediaStream>, mut sidecars: Vec<SidecarSubtitle>) -> Tracks {
    let mut video_tracks = Vec::new();
    let mut audio_tracks = Vec::new();
    let mut subtitle_tracks = Vec::new();
    for stream in streams {
        let MediaStream {
            index,
            codec,
            metadata,
            ..
        } = stream;
        match metadata {
            StreamMetadata::Video(video) => video_tracks.push(VideoTrack {
                index,
                codec,
                width: video.width,
                height: video.height,
                frame_rate: video
                    .frame_rate
                    .filter(|rate| rate.is_finite() && *rate > 0.0),
                bit_rate: video.bit_rate.filter(|rate| *rate > 0),
                hdr_format: video.hdr_format,
            }),
            StreamMetadata::Audio(audio) => audio_tracks.push(AudioTrack {
                index,
                codec,
                language: audio.language,
                title: audio.title,
                channels: audio.channels,
                channel_layout: audio.channel_layout,
                sample_rate: Some(audio.sample_rate).filter(|rate| *rate > 0),
                bit_rate: audio.bit_rate.filter(|rate| *rate > 0),
                is_default: audio.is_default,
                is_forced: audio.is_forced,
            }),
            StreamMetadata::Subtitle(subtitle) => subtitle_tracks.push(SubtitleTrack {
                origin: SubtitleOrigin::Embedded,
                index: Some(index),
                sidecar_id: None,
                is_text: is_text_subtitle_codec(&codec),
                codec,
                language: subtitle.language,
                title: subtitle.title,
                is_default: subtitle.is_default,
                is_forced: subtitle.is_forced,
                is_hearing_impaired: subtitle.is_hearing_impaired,
                url: None,
                webvtt_url: None,
            }),
        }
    }
    video_tracks.sort_by_key(|track| track.index);
    audio_tracks.sort_by_key(|track| track.index);
    subtitle_tracks.sort_by_key(|track| track.index);

    // Sidecars after the file's own tracks, grouped by language (untagged
    // last), full subtitles before forced ones, then by title and id so the
    // order never depends on how the store returned them.
    sidecars.sort_by(|a, b| {
        (
            a.info.language.is_none(),
            &a.info.language,
            a.info.is_forced,
            &a.info.title,
            a.id,
        )
            .cmp(&(
                b.info.language.is_none(),
                &b.info.language,
                b.info.is_forced,
                &b.info.title,
                b.id,
            ))
    });
    subtitle_tracks.extend(sidecars.into_iter().map(|sidecar| {
        let SidecarSubtitle {
            id,
            info,
            size_bytes,
            ..
        } = sidecar;
        SubtitleTrack {
            origin: SubtitleOrigin::Sidecar,
            index: None,
            sidecar_id: Some(id),
            codec: info.format.codec_name().to_string(),
            language: info.language,
            title: info.title,
            is_default: info.is_default,
            is_forced: info.is_forced,
            is_hearing_impaired: info.is_sdh,
            is_text: true,
            url: Some(subtitle_path(file_id, id)),
            webvtt_url: has_webvtt_rendition(info.format, size_bytes)
                .then(|| subtitle_webvtt_path(file_id, id)),
        }
    }));

    Tracks {
        video: video_tracks,
        audio: audio_tracks,
        subtitle: subtitle_tracks,
    }
}

#[cfg(test)]
#[path = "sources_unit_tests.rs"]
mod sources_unit_tests;
