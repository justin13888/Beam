//! Writes Matroska files of uncompressed pictures and sound, for tests that
//! must say what a file holds packet by packet. Written by hand because the
//! FFmpeg Beam links has no muxer to write one with (scripts/build-ffmpeg.sh).

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// The track number of the picture, 4:2:0 planar.
pub const VIDEO: u8 = 1;
/// The track number of the sound, 16-bit little-endian.
pub const AUDIO: u8 = 2;

/// What a file holds besides its blocks.
pub struct Tracks {
    /// The picture's width and height, for a file with one.
    pub video: Option<(u64, u64)>,
    pub audio_rate: u32,
    pub audio_channels: u64,
}

/// One packet of a file.
pub struct Block {
    pub track: u8,
    pub at_ms: u64,
    pub data: Vec<u8>,
}

/// One element: its id, its size and `body`.
fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = id
        .to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect();
    // Always the eight-byte form of a size.
    out.extend_from_slice(&(body.len() as u64 | 1 << 56).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn uint(id: u32, value: u64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

fn float(id: u32, value: f64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

/// What precedes the clusters, the same length whatever the two values are.
fn segment_head(tracks: &Tracks, duration_ms: u64, cues_at: u64) -> Vec<u8> {
    let seek = [
        element(0x53AB, &0x1C53_BB6B_u32.to_be_bytes()),
        uint(0x53AC, cues_at),
    ];
    let info = [
        uint(0x2A_D7B1, 1_000_000), // timestamps are in milliseconds
        float(0x4489, duration_ms as f64),
    ];
    let track = |number: u8, kind: u64, codec: &str, settings: Vec<u8>| {
        let entry = [
            uint(0xD7, number.into()),
            uint(0x73C5, number.into()),
            uint(0x83, kind),
            uint(0x9C, 0), // no lacing
            element(0x86, codec.as_bytes()),
            settings,
        ];
        element(0xAE, &entry.concat())
    };
    let mut entries = Vec::new();
    if let Some((width, height)) = tracks.video {
        let picture = [
            uint(0xB0, width),
            uint(0xBA, height),
            element(0x2E_B524, b"I420"),
        ];
        entries.extend(track(
            VIDEO,
            1,
            "V_UNCOMPRESSED",
            element(0xE0, &picture.concat()),
        ));
    }
    let sound = [
        float(0xB5, tracks.audio_rate.into()),
        uint(0x9F, tracks.audio_channels),
        uint(0x6264, 16),
    ];
    entries.extend(track(
        AUDIO,
        2,
        "A_PCM/INT/LIT",
        element(0xE1, &sound.concat()),
    ));
    [
        element(0x114D_9B74, &element(0x4DBB, &seek.concat())),
        element(0x1549_A966, &info.concat()),
        element(0x1654_AE6B, &entries),
    ]
    .concat()
}

/// Write `blocks` in order, each in a cluster of its own, lasting
/// `duration_ms`. The index lists the pictures, or the sound where there are
/// none.
pub fn write(path: &Path, tracks: &Tracks, duration_ms: u64, blocks: impl Iterator<Item = Block>) {
    let mut file = File::create(path).expect("create the file");
    let doctype = [
        element(0x4282, b"matroska"),
        uint(0x4287, 4),
        uint(0x4285, 2),
    ];
    file.write_all(&element(0x1A45_DFA3, &doctype.concat()))
        .and_then(|()| file.write_all(&0x1853_8067_u32.to_be_bytes()))
        .and_then(|()| file.write_all(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]))
        .expect("write the header");
    // Positions in the index are counted from here. The segment runs to the
    // end of the file.
    let start = file.stream_position().expect("the position");
    let head = segment_head(tracks, duration_ms, 0);
    file.write_all(&head).expect("write the header");
    let mut at = head.len() as u64;

    let indexed = if tracks.video.is_some() { VIDEO } else { AUDIO };
    let mut cues = Vec::new();
    for Block { track, at_ms, data } in blocks {
        if track == indexed {
            let position = [uint(0xF7, track.into()), uint(0xF1, at)];
            let cue = [uint(0xB3, at_ms), element(0xB7, &position.concat())];
            cues.extend(element(0xBB, &cue.concat()));
        }
        // The track, a time of zero from the cluster's, and "a keyframe".
        let block = [&[0x80 | track, 0, 0, 0x80], data.as_slice()].concat();
        let cluster = [uint(0xE7, at_ms), element(0xA3, &block)];
        let cluster = element(0x1F43_B675, &cluster.concat());
        file.write_all(&cluster).expect("write a cluster");
        at += cluster.len() as u64;
    }
    file.write_all(&element(0x1C53_BB6B, &cues))
        .and_then(|()| file.seek(SeekFrom::Start(start)))
        .and_then(|_| file.write_all(&segment_head(tracks, duration_ms, at)))
        .expect("write the index");
}
