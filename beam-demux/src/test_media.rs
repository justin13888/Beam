//! Files for the tests: the committed fixtures, and a writer for the shapes no
//! fixture has.
//!
//! The fixtures are real FFmpeg output (`beam-client-core/fixtures/README.md`)
//! and are preferred. The writer is for what FFmpeg does not produce -- several
//! frames to a block, stripped headers, a track that stops -- and writes only
//! the elements the format requires.

use crate::byte_source::InMemoryByteSource;
use crate::fmp4::Remuxer;
use std::sync::Arc;

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../beam-client-core/fixtures/", $name))
    };
}

pub(crate) const HEVC: &[u8] = fixture!("hevc.mkv");
pub(crate) const H264_AAC: &[u8] = fixture!("h264_aac.mkv");
pub(crate) const VP9_OPUS: &[u8] = fixture!("vp9_opus.webm");
pub(crate) const H264_GOP3: &[u8] = fixture!("h264_gop3.mkv");
pub(crate) const H264_SRT: &[u8] = fixture!("h264_srt.mkv");
pub(crate) const H264_BFRAMES: &[u8] = fixture!("h264_bframes.mkv");
/// FFprobe's `pts_time,flags` for every video packet of [`H264_BFRAMES`].
pub(crate) const H264_BFRAMES_PACKETS: &str =
    include_str!("../../beam-client-core/fixtures/h264_bframes.packets.csv");
pub(crate) const H264_AC3_EAC3_FLAC: &[u8] = fixture!("h264_ac3_eac3_flac.mkv");

pub(crate) fn remuxer(bytes: &[u8]) -> Remuxer {
    Remuxer::open(Arc::new(InMemoryByteSource::new(bytes.to_vec())), None).expect("opens")
}

/// An element: its ID, its size and its content.
pub(crate) fn element(id: u32, content: &[u8]) -> Vec<u8> {
    let id = id.to_be_bytes();
    let first = id.iter().position(|&byte| byte != 0).expect("an ID");
    let mut out = id[first..].to_vec();
    // The eight-byte size, which every length fits.
    out.extend((1 << 56 | content.len() as u64).to_be_bytes());
    out.extend(content);
    out
}

fn number(id: u32, value: u64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

/// One track of a written file.
pub(crate) struct TrackSpec {
    pub(crate) number: u8,
    pub(crate) is_video: bool,
    pub(crate) codec_id: &'static str,
    pub(crate) private: Vec<u8>,
    /// Extra children of the `TrackEntry`, already encoded.
    pub(crate) extra: Vec<u8>,
    /// Extra children of its `Video`, already encoded.
    pub(crate) video_extra: Vec<u8>,
}

impl TrackSpec {
    pub(crate) fn h264(number: u8) -> Self {
        Self {
            number,
            is_video: true,
            codec_id: "V_MPEG4/ISO/AVC",
            private: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0],
            extra: Vec::new(),
            video_extra: Vec::new(),
        }
    }

    pub(crate) fn aac(number: u8) -> Self {
        Self {
            number,
            is_video: false,
            codec_id: "A_AAC",
            private: vec![0x11, 0x90], // AAC-LC, 48 kHz, stereo
            extra: Vec::new(),
            video_extra: Vec::new(),
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut entry = [
            number(0xD7, u64::from(self.number)),
            number(0x73C5, u64::from(self.number)),
            number(0x83, if self.is_video { 1 } else { 2 }),
            element(0x86, self.codec_id.as_bytes()),
            element(0x63A2, &self.private),
        ]
        .concat();
        entry.extend(&self.extra);
        entry.extend(if self.is_video {
            let mut video = [number(0xB0, 64), number(0xBA, 64)].concat();
            video.extend(&self.video_extra);
            element(0xE0, &video)
        } else {
            let rate = element(0xB5, &48_000_f64.to_be_bytes());
            element(0xE1, &[rate, number(0x9F, 2)].concat())
        });
        element(0xAE, &entry)
    }
}

/// `ContentEncodings` holding one encoding of every frame.
pub(crate) fn compression(algorithm: u64, settings: &[u8]) -> Vec<u8> {
    let compression = [number(0x4254, algorithm), element(0x4255, settings)].concat();
    let encoding = [
        number(0x5031, 0),
        number(0x5032, 1),
        number(0x5033, 0),
        element(0x5034, &compression),
    ]
    .concat();
    element(0x6D80, &element(0x6240, &encoding))
}

/// A `Colour` element: matrix, transfer and primaries, full range.
pub(crate) fn colour(matrix: u64, transfer: u64, primaries: u64) -> Vec<u8> {
    let children = [
        number(0x55B1, matrix),
        number(0x55B9, 2),
        number(0x55BA, transfer),
        number(0x55BB, primaries),
    ];
    element(0x55B0, &children.concat())
}

pub(crate) fn display_size(width: u64, height: u64) -> Vec<u8> {
    [number(0x54B0, width), number(0x54BA, height)].concat()
}

/// One block of a written file.
#[derive(Clone)]
pub(crate) struct Block {
    pub(crate) track: u8,
    pub(crate) at_ms: u64,
    pub(crate) is_keyframe: bool,
    /// More than one is written as a fixed-size lace.
    pub(crate) frames: Vec<Vec<u8>>,
}

pub(crate) fn block(track: u8, at_ms: u64, is_keyframe: bool, data: &[u8]) -> Block {
    Block {
        track,
        at_ms,
        is_keyframe,
        frames: vec![data.to_vec()],
    }
}

/// A Matroska file of these tracks and blocks, each block in its own cluster.
pub(crate) fn matroska(
    duration_ms: Option<u32>,
    tracks: &[TrackSpec],
    blocks: &[Block],
) -> Vec<u8> {
    write_file(duration_ms, tracks, blocks, false)
}

/// [`matroska`], with an index of every keyframe after the last cluster.
pub(crate) fn indexed_matroska(tracks: &[TrackSpec], blocks: &[Block]) -> Vec<u8> {
    write_file(None, tracks, blocks, true)
}

/// A `SeekHead` naming where these elements are. Its own size does not depend
/// on what it says.
fn seek_head(entries: &[(u32, u64)]) -> Vec<u8> {
    let entries: Vec<u8> = entries
        .iter()
        .flat_map(|&(id, position)| {
            let entry = [element(0x53AB, &id.to_be_bytes()), number(0x53AC, position)];
            element(0x4DBB, &entry.concat())
        })
        .collect();
    element(0x114D_9B74, &entries)
}

/// A subtitle track, in the `extra` of which any encoding goes.
pub(crate) fn subtitles(number: u8, codec_id: &str, private: &[u8], extra: &[u8]) -> Vec<u8> {
    let entry = [
        self::number(0xD7, u64::from(number)),
        self::number(0x73C5, u64::from(number)),
        self::number(0x83, 0x11),
        element(0x86, codec_id.as_bytes()),
        element(0x63A2, private),
        extra.to_vec(),
    ];
    element(0xAE, &entry.concat())
}

/// `Attachments` holding these files.
pub(crate) fn attachments(files: &[&[u8]]) -> Vec<u8> {
    let files: Vec<u8> = files
        .iter()
        .flat_map(|data| {
            let file = [
                element(0x466E, b"a name"),
                element(0x4660, b"application/octet-stream"),
                element(0x465C, data),
                number(0x46AE, 1),
            ];
            element(0x61A7, &file.concat())
        })
        .collect();
    element(0x1941_A469, &files)
}

/// `file` with this element put at the end of its Segment's `Tracks`, or, for
/// anything but a track, right after them.
pub(crate) fn with_element(file: &[u8], added: &[u8]) -> Vec<u8> {
    const SIZE: usize = 8;
    let find = |id: &[u8]| {
        let at = file.windows(id.len()).position(|window| window == id);
        at.expect("the element") + id.len()
    };
    let grow = |out: &mut Vec<u8>, at: usize| {
        let size = u64::from_be_bytes(out[at..at + SIZE].try_into().expect("a size"));
        out[at..at + SIZE].copy_from_slice(&(size + added.len() as u64).to_be_bytes());
    };
    let (segment, tracks) = (
        find(&[0x18, 0x53, 0x80, 0x67]),
        find(&[0x16, 0x54, 0xAE, 0x6B]),
    );
    let size = u64::from_be_bytes(file[tracks..tracks + SIZE].try_into().expect("a size"));
    let end = tracks + SIZE + (size & ((1 << 56) - 1)) as usize;
    let mut out = file.to_vec();
    out.splice(end..end, added.iter().copied());
    grow(&mut out, segment);
    if added[0] == 0xAE {
        grow(&mut out, tracks);
    }
    out
}

fn write_file(
    duration_ms: Option<u32>,
    tracks: &[TrackSpec],
    blocks: &[Block],
    is_indexed: bool,
) -> Vec<u8> {
    let header = [
        number(0x4286, 1),
        number(0x42F7, 1),
        number(0x42F2, 4),
        number(0x42F3, 8),
        element(0x4282, b"matroska"),
        number(0x4287, 4),
        number(0x4285, 2),
    ]
    .concat();
    let mut info = [
        number(0x2AD7B1, 1_000_000),
        element(0x4D80, b"beam"),
        element(0x5741, b"beam"),
    ]
    .concat();
    if let Some(duration) = duration_ms {
        info.extend(element(0x4489, &f64::from(duration).to_be_bytes()));
    }
    let entries: Vec<u8> = tracks.iter().flat_map(TrackSpec::encode).collect();
    const INFO: u32 = 0x1549_A966;
    const TRACKS: u32 = 0x1654_AE6B;
    const CUES: u32 = 0x1C53_BB6B;
    let info = element(INFO, &info);
    let mut places = [(INFO, 0), (TRACKS, 0), (CUES, 0)];
    let mut segment = Vec::new();
    if is_indexed {
        places[0].1 = seek_head(&places).len() as u64;
        places[1].1 = places[0].1 + info.len() as u64;
        segment = seek_head(&places);
    }
    segment.extend(info);
    segment.extend(element(TRACKS, &entries));
    let mut cues = Vec::new();
    for block in blocks {
        const FIXED_SIZE_LACING: u8 = 0x04;
        let mut flags = u8::from(block.is_keyframe) << 7;
        let mut content = vec![0x80 | block.track, 0, 0];
        let mut lace = Vec::new();
        if block.frames.len() > 1 {
            flags |= FIXED_SIZE_LACING;
            lace.push(block.frames.len() as u8 - 1);
        }
        content.push(flags);
        content.extend(lace);
        content.extend(block.frames.concat());
        let cluster = [number(0xE7, block.at_ms), element(0xA3, &content)].concat();
        if block.is_keyframe {
            let place = [
                number(0xF7, u64::from(block.track)),
                number(0xF1, segment.len() as u64),
            ];
            let point = [number(0xB3, block.at_ms), element(0xB7, &place.concat())];
            cues.extend(element(0xBB, &point.concat()));
        }
        segment.extend(element(0x1F43_B675, &cluster));
    }
    if is_indexed {
        places[2].1 = segment.len() as u64;
        let head = seek_head(&places);
        segment[..head.len()].copy_from_slice(&head);
        segment.extend(element(CUES, &cues));
    }
    [
        element(0x1A45_DFA3, &header),
        element(0x1853_8067, &segment),
    ]
    .concat()
}
