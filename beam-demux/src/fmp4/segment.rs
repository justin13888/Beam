//! The two kinds of segment Media Source Extensions takes: one that describes a
//! track, and those that carry its samples.

use super::boxes::{
    full_box, mp4_box, patch_u32, put_identity_matrix, put_u16, put_u32, put_u64, put_zeros,
    u32_len,
};
use super::codec::MediaFormat;
use super::timing::{TIMESCALE, TimedSample};
use crate::mkv::{ExtractorTrack, TrackKind};

/// Every segment holds one track, in a source buffer of its own.
const TRACK_ID: u32 = 1;

/// An initialisation segment for `track`.
pub(super) fn init_segment(track: &ExtractorTrack, format: &MediaFormat) -> Vec<u8> {
    let is_video = track.kind == TrackKind::Video;
    let mut out = Vec::new();
    mp4_box(&mut out, b"ftyp", |out| {
        out.extend_from_slice(b"iso6");
        put_u32(out, 0);
        // `cmf2`: composition offsets may be negative (ISO/IEC 23000-19).
        out.extend_from_slice(b"iso6cmf2mp41");
    });
    mp4_box(&mut out, b"moov", |out| {
        full_box(out, b"mvhd", 0, 0, |out| {
            put_zeros(out, 8); // creation and modification times
            put_u32(out, TIMESCALE);
            put_u32(out, 0); // duration: the fragments say
            put_u32(out, 0x0001_0000); // rate
            put_u16(out, 0x0100); // volume
            put_zeros(out, 10);
            put_identity_matrix(out);
            put_zeros(out, 24);
            put_u32(out, TRACK_ID + 1); // next_track_ID
        });
        mp4_box(out, b"trak", |out| {
            // Enabled, and in the presentation.
            full_box(out, b"tkhd", 0, 3, |out| {
                put_zeros(out, 8);
                put_u32(out, TRACK_ID);
                put_zeros(out, 4 + 4 + 8 + 2 + 2);
                put_u16(out, if is_video { 0 } else { 0x0100 }); // volume
                put_u16(out, 0);
                put_identity_matrix(out);
                put_u32(out, track.width.min(0xFFFF) << 16);
                put_u32(out, track.height.min(0xFFFF) << 16);
            });
            mp4_box(out, b"mdia", |out| put_media(out, is_video, format));
        });
        mp4_box(out, b"mvex", |out| {
            full_box(out, b"trex", 0, 0, |out| {
                put_u32(out, TRACK_ID);
                put_u32(out, 1); // default_sample_description_index
                put_zeros(out, 12);
            });
        });
    });
    out
}

fn put_media(out: &mut Vec<u8>, is_video: bool, format: &MediaFormat) {
    const UNDETERMINED_LANGUAGE: u16 = 0x55C4;

    full_box(out, b"mdhd", 0, 0, |out| {
        put_zeros(out, 8);
        put_u32(out, TIMESCALE);
        put_u32(out, 0);
        put_u16(out, UNDETERMINED_LANGUAGE);
        put_u16(out, 0);
    });
    full_box(out, b"hdlr", 0, 0, |out| {
        put_u32(out, 0);
        out.extend_from_slice(if is_video { b"vide" } else { b"soun" });
        put_zeros(out, 12);
        out.push(0); // name
    });
    mp4_box(out, b"minf", |out| {
        if is_video {
            full_box(out, b"vmhd", 0, 1, |out| put_zeros(out, 8));
        } else {
            full_box(out, b"smhd", 0, 0, |out| put_zeros(out, 4));
        }
        mp4_box(out, b"dinf", |out| {
            full_box(out, b"dref", 0, 0, |out| {
                put_u32(out, 1);
                full_box(out, b"url ", 0, 1, |_| {}); // in this file
            });
        });
        mp4_box(out, b"stbl", |out| {
            full_box(out, b"stsd", 0, 0, |out| {
                put_u32(out, 1);
                out.extend_from_slice(&format.entry);
            });
            // The sample tables are empty: every sample is in a fragment.
            full_box(out, b"stts", 0, 0, |out| put_u32(out, 0));
            full_box(out, b"stsc", 0, 0, |out| put_u32(out, 0));
            full_box(out, b"stsz", 0, 0, |out| put_zeros(out, 8));
            full_box(out, b"stco", 0, 0, |out| put_u32(out, 0));
        });
    });
}

/// A media segment holding `samples`, which must not be empty.
pub(super) fn media_segment(sequence: u32, samples: &[TimedSample]) -> Vec<u8> {
    const DEFAULT_BASE_IS_MOOF: u32 = 0x02_0000;
    /// Data offset, then per sample: duration, size, flags, composition offset.
    const RUN_FIELDS: u32 = 0x01 | 0x100 | 0x200 | 0x400 | 0x800;
    const KEYFRAME: u32 = 0x0200_0000;
    const NOT_KEYFRAME: u32 = 0x0101_0000;

    let payload: usize = samples.iter().map(|timed| timed.sample.data.len()).sum();
    let mut out = Vec::with_capacity(payload + samples.len() * 16 + 128);
    let mut data_offset_at = 0;
    mp4_box(&mut out, b"moof", |out| {
        full_box(out, b"mfhd", 0, 0, |out| put_u32(out, sequence));
        mp4_box(out, b"traf", |out| {
            full_box(out, b"tfhd", 0, DEFAULT_BASE_IS_MOOF, |out| {
                put_u32(out, TRACK_ID);
            });
            full_box(out, b"tfdt", 1, 0, |out| {
                put_u64(out, samples.first().map_or(0, |timed| timed.decoded_at));
            });
            full_box(out, b"trun", 1, RUN_FIELDS, |out| {
                put_u32(out, u32_len(samples.len()));
                data_offset_at = out.len();
                put_u32(out, 0);
                for timed in samples {
                    let sample = &timed.sample;
                    put_u32(out, timed.duration);
                    put_u32(out, u32_len(sample.data.len()));
                    put_u32(
                        out,
                        if sample.is_keyframe {
                            KEYFRAME
                        } else {
                            NOT_KEYFRAME
                        },
                    );
                    let offset = sample.presented_at as i64 - timed.decoded_at as i64;
                    let offset = offset.clamp(i64::from(i32::MIN), i64::from(i32::MAX));
                    out.extend_from_slice(&(offset as i32).to_be_bytes());
                }
            });
        });
    });
    const BOX_HEADER: usize = 8;
    let data_offset = u32_len(out.len() + BOX_HEADER);
    patch_u32(&mut out, data_offset_at, data_offset);
    mp4_box(&mut out, b"mdat", |out| {
        for timed in samples {
            out.extend_from_slice(&timed.sample.data);
        }
    });
    out
}
