//! What a decoder needs to know about a track, in MP4's terms.
//!
//! A Matroska track describes its codec with a `CodecID` and private bytes. A
//! browser wants the same facts twice over: as an RFC 6381 codec string, to
//! answer whether it can decode the track at all, and as the sample entry of an
//! MP4 initialisation segment. Both are built here, from one reading of the
//! private bytes, so they cannot disagree.
//!
//! VP9, AC-3 and E-AC-3 often carry no private bytes, because every frame says
//! what a decoder needs. For those the first frame is read instead.

use super::bits::{BitReader, pack_bits};
use super::boxes::{full_box, mp4_box, put_u16, put_u32, put_zeros, u32_len};
use crate::codec::{AudioCodec, VideoCodec};
use crate::mkv::{ExtractorTrack, TrackKind, VideoShape};

/// A track a browser may be asked to decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFormat {
    /// The RFC 6381 codec string.
    pub codec: String,
    /// The sample entry box, whole.
    pub(super) entry: Vec<u8>,
}

/// Describe a video or audio track, or say why it cannot be repackaged.
///
/// `first_frame` is the track's first frame, where one was found.
pub(super) fn media_format(
    track: &ExtractorTrack,
    shape: &VideoShape,
    first_frame: Option<&[u8]>,
) -> Result<MediaFormat, String> {
    match track.kind {
        TrackKind::Video => video_format(track, shape, first_frame),
        TrackKind::Audio => audio_format(track, first_frame),
        TrackKind::Subtitle | TrackKind::Other => Err("it carries no audio or video".to_owned()),
    }
}

fn video_format(
    track: &ExtractorTrack,
    shape: &VideoShape,
    first_frame: Option<&[u8]>,
) -> Result<MediaFormat, String> {
    let private = track.codec_private.as_slice();
    let (kind, codec, config) = match track.video_codec {
        Some(VideoCodec::H264) => {
            let codec = avc_codec_string(private).ok_or_else(missing_configuration)?;
            (b"avc1", codec, config_box(b"avcC", private))
        }
        Some(VideoCodec::H265) => {
            let codec = hevc_codec_string(private).ok_or_else(missing_configuration)?;
            // Matroska files from before the format was final say version 0.
            let mut record = private.to_vec();
            record[0] = 1;
            (b"hvc1", codec, config_box(b"hvcC", &record))
        }
        Some(VideoCodec::Av1) => {
            let codec = av1_codec_string(private).ok_or_else(missing_configuration)?;
            (b"av01", codec, config_box(b"av1C", private))
        }
        Some(VideoCodec::Vp9) => {
            let vp9 = first_frame
                .and_then(Vp9Config::from_keyframe)
                .ok_or_else(missing_configuration)?;
            let level = vp9_level(track.width, track.height);
            let codec = format!("vp09.{:02}.{level:02}.{:02}", vp9.profile, vp9.bit_depth);
            (b"vp09", codec, vp9.config_box(level, shape))
        }
        _ => {
            return Err(format!(
                "{} video cannot be repackaged for a browser",
                track.codec_id
            ));
        }
    };

    let mut entry = Vec::new();
    mp4_box(&mut entry, kind, |out| {
        put_zeros(out, 6);
        put_u16(out, 1); // data_reference_index
        put_zeros(out, 16);
        put_u16(out, clamp_u16(track.width));
        put_u16(out, clamp_u16(track.height));
        put_u32(out, 0x0048_0000); // 72 dpi, both ways
        put_u32(out, 0x0048_0000);
        put_u32(out, 0);
        put_u16(out, 1); // frame_count
        put_zeros(out, 32); // compressorname
        put_u16(out, 0x0018); // depth
        put_u16(out, u16::MAX); // pre_defined, -1
        out.extend_from_slice(&config);
        if let Some(colour) = shape.colour {
            mp4_box(out, b"colr", |out| {
                out.extend_from_slice(b"nclx");
                put_u16(out, u16::from(colour.primaries));
                put_u16(out, u16::from(colour.transfer));
                put_u16(out, u16::from(colour.matrix));
                out.push(u8::from(colour.is_full_range) << 7);
            });
        }
        if let Some((horizontal, vertical)) = shape.pixel_aspect {
            mp4_box(out, b"pasp", |out| {
                put_u32(out, horizontal);
                put_u32(out, vertical);
            });
        }
    });
    Ok(MediaFormat { codec, entry })
}

fn audio_format(track: &ExtractorTrack, first_frame: Option<&[u8]>) -> Result<MediaFormat, String> {
    let private = track.codec_private.as_slice();
    let (kind, codec, config) = match track.audio_codec {
        Some(AudioCodec::Aac) => {
            let object_type = aac_object_type(private).ok_or_else(missing_configuration)?;
            let codec = format!("mp4a.40.{object_type}");
            (b"mp4a", codec, esds_box(AAC_OBJECT_TYPE, private))
        }
        Some(AudioCodec::Mp3) => (
            b"mp4a",
            "mp4a.6B".to_owned(),
            esds_box(MP3_OBJECT_TYPE, &[]),
        ),
        Some(AudioCodec::Opus) => {
            let config = opus_specific_box(private).ok_or_else(missing_configuration)?;
            (b"Opus", "opus".to_owned(), config)
        }
        Some(AudioCodec::Flac) => {
            let config = flac_specific_box(private).ok_or_else(missing_configuration)?;
            (b"fLaC", "flac".to_owned(), config)
        }
        Some(AudioCodec::Ac3) => {
            let config = first_frame
                .and_then(ac3_specific_box)
                .ok_or_else(missing_configuration)?;
            (b"ac-3", "ac-3".to_owned(), config)
        }
        Some(AudioCodec::Eac3) => {
            let config = first_frame
                .and_then(eac3_specific_box)
                .ok_or_else(missing_configuration)?;
            (b"ec-3", "ec-3".to_owned(), config)
        }
        _ => {
            return Err(format!(
                "{} audio cannot be repackaged for a browser",
                track.codec_id
            ));
        }
    };

    let entry = audio_entry(kind, track.channels, track.sample_rate, &config);
    Ok(MediaFormat { codec, entry })
}

/// FLAC written here: sixteen-bit frames of `samples` at most.
pub(super) fn flac_format(channels: u8, rate: u32, samples: u16) -> MediaFormat {
    const SHORTEST_BLOCK: u32 = 16;
    const BITS: u32 = 16;

    let samples = u32::from(samples);
    let mut stream_info = pack_bits(&[
        (SHORTEST_BLOCK, 16),
        (samples.max(SHORTEST_BLOCK), 16),
        (0, 24), // the frames' sizes in bytes, not known
        (0, 24),
        (rate, 20),
        (u32::from(channels) - 1, 3),
        (BITS - 1, 5),
        (0, 4), // the count of samples, not known
        (0, 32),
    ]);
    put_zeros(&mut stream_info, 16); // nor their checksum
    let config = flac_box(&stream_info);
    MediaFormat {
        codec: "flac".to_owned(),
        entry: audio_entry(b"fLaC", channels.into(), rate, &config),
    }
}

fn audio_entry(kind: &[u8; 4], channels: u16, rate: u32, config: &[u8]) -> Vec<u8> {
    let mut entry = Vec::new();
    mp4_box(&mut entry, kind, |out| {
        put_zeros(out, 6);
        put_u16(out, 1); // data_reference_index
        put_zeros(out, 8);
        put_u16(out, channels);
        put_u16(out, 16); // samplesize
        put_zeros(out, 4);
        // 16.16, so a rate past 65535 Hz does not fit; the codec's own
        // configuration states it.
        put_u16(out, u16::try_from(rate).unwrap_or(0));
        put_u16(out, 0);
        out.extend_from_slice(config);
    });
    entry
}

fn missing_configuration() -> String {
    "its codec configuration is missing or damaged".to_owned()
}

fn clamp_u16(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

fn config_box(kind: &[u8; 4], record: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    mp4_box(&mut out, kind, |out| out.extend_from_slice(record));
    out
}

/// `avc1.PPCCLL`, from an `AVCDecoderConfigurationRecord`.
fn avc_codec_string(record: &[u8]) -> Option<String> {
    match record {
        // Six bytes of header, then the counts of parameter sets.
        [1, profile, compatibility, level, _, _, _, ..] => {
            Some(format!("avc1.{profile:02X}{compatibility:02X}{level:02X}"))
        }
        _ => None,
    }
}

/// `hvc1.…`, from an `HEVCDecoderConfigurationRecord` (ISO/IEC 14496-15,
/// annex E).
fn hevc_codec_string(record: &[u8]) -> Option<String> {
    let header: &[u8; 23] = record.first_chunk()?;
    let space = ["", "A", "B", "C"][usize::from(header[1] >> 6)];
    let tier = if header[1] & 0x20 == 0 { 'L' } else { 'H' };
    let profile = header[1] & 0x1F;
    let compatibility =
        u32::from_be_bytes([header[2], header[3], header[4], header[5]]).reverse_bits();
    let level = header[12];
    let mut codec = format!("hvc1.{space}{profile}.{compatibility:X}.{tier}{level}");
    let constraints = &header[6..12];
    let stated = constraints
        .iter()
        .rposition(|&byte| byte != 0)
        .map_or(0, |last| last + 1);
    for byte in &constraints[..stated] {
        codec.push_str(&format!(".{byte:X}"));
    }
    Some(codec)
}

/// `av01.P.LLT.DD`, from an `AV1CodecConfigurationRecord`.
fn av1_codec_string(record: &[u8]) -> Option<String> {
    let [0x81, profile_level, flags, _, ..] = *record else {
        return None;
    };
    let profile = profile_level >> 5;
    let level = profile_level & 0x1F;
    let tier = if flags & 0x80 == 0 { 'M' } else { 'H' };
    let bit_depth = match (flags & 0x40 != 0, flags & 0x20 != 0) {
        (false, _) => 8,
        (true, false) => 10,
        (true, true) => 12,
    };
    Some(format!("av01.{profile}.{level:02}{tier}.{bit_depth:02}"))
}

/// What a VP9 keyframe's uncompressed header says of its stream.
#[derive(Debug, PartialEq, Eq)]
struct Vp9Config {
    profile: u32,
    bit_depth: u32,
    /// `chroma_subsampling` as `vpcC` numbers it.
    chroma_subsampling: u32,
    is_full_range: bool,
}

impl Vp9Config {
    /// Read the start of a keyframe (VP9 bitstream specification, 6.2).
    fn from_keyframe(frame: &[u8]) -> Option<Self> {
        const SYNC_CODE: u32 = 0x0049_8342;
        const COLOUR_SPACE_RGB: u32 = 7;

        let mut bits = BitReader::new(frame);
        if bits.read(2)? != 2 {
            return None; // frame_marker
        }
        let profile = bits.read(1)? | bits.read(1)? << 1;
        if profile == 3 && bits.flag()? {
            return None; // reserved
        }
        let shows_existing_frame = bits.flag()?;
        let is_inter_frame = bits.flag()?;
        if shows_existing_frame || is_inter_frame {
            return None;
        }
        bits.read(2)?; // show_frame, error_resilient_mode
        if bits.read(24)? != SYNC_CODE {
            return None;
        }

        let bit_depth = match profile >= 2 {
            true if bits.flag()? => 12,
            true => 10,
            false => 8,
        };
        let is_rgb = bits.read(3)? == COLOUR_SPACE_RGB;
        let is_full_range = is_rgb || bits.flag()?;
        // Profiles 0 and 2 are 4:2:0 by definition; the others say.
        let chroma_subsampling = if is_rgb {
            3
        } else if profile & 1 == 0 {
            1
        } else {
            match (bits.flag()?, bits.flag()?) {
                (true, true) => 1,
                (true, false) => 2,
                (false, _) => 3,
            }
        };
        Some(Self {
            profile,
            bit_depth,
            chroma_subsampling,
            is_full_range,
        })
    }

    /// `vpcC`, from the "VP Codec ISO Media File Format Binding".
    fn config_box(&self, level: u8, shape: &VideoShape) -> Vec<u8> {
        const UNSPECIFIED: u8 = 2;

        let mut out = Vec::new();
        full_box(&mut out, b"vpcC", 1, 0, |out| {
            out.push(self.profile as u8);
            out.push(level);
            let is_full_range = shape
                .colour
                .map_or(self.is_full_range, |colour| colour.is_full_range);
            out.extend(pack_bits(&[
                (self.bit_depth, 4),
                (self.chroma_subsampling, 3),
                (u32::from(is_full_range), 1),
            ]));
            match shape.colour {
                Some(colour) => {
                    out.extend([colour.primaries, colour.transfer, colour.matrix]);
                }
                None => out.extend([UNSPECIFIED; 3]),
            }
            put_u16(out, 0); // codecInitializationDataSize
        });
        out
    }
}

/// The VP9 level a picture of this size needs, times ten. The container states
/// no level, and the frame rate it also depends on is not known here, so this
/// is the higher level of each picture size.
fn vp9_level(width: u32, height: u32) -> u8 {
    let picture = u64::from(width) * u64::from(height);
    for (limit, level) in [
        (36_864, 10),
        (73_728, 11),
        (122_880, 20),
        (245_760, 21),
        (552_960, 30),
        (983_040, 31),
        (2_228_224, 41),
        (8_912_896, 51),
    ] {
        if picture <= limit {
            return level;
        }
    }
    61
}

/// `objectTypeIndication` for MPEG-4 audio.
const AAC_OBJECT_TYPE: u8 = 0x40;
/// `objectTypeIndication` for MPEG-1 audio, layer III included.
const MP3_OBJECT_TYPE: u8 = 0x6B;

/// The audio object type an `AudioSpecificConfig` opens with.
fn aac_object_type(config: &[u8]) -> Option<u32> {
    const ESCAPE: u32 = 31;
    let mut bits = BitReader::new(config);
    match bits.read(5)? {
        0 => None,
        ESCAPE => Some(32 + bits.read(6)?),
        object_type => Some(object_type),
    }
}

/// `esds`: an elementary stream descriptor around the decoder's own
/// configuration (ISO/IEC 14496-1, 7.2.6).
fn esds_box(object_type: u8, specific_config: &[u8]) -> Vec<u8> {
    fn descriptor(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
        out.push(tag);
        // The length in the four-byte form every reader accepts, seven bits to
        // a byte.
        let length = u32_len(body.len());
        for shift in [21, 14, 7] {
            out.push(0x80 | (length >> shift & 0x7F) as u8);
        }
        out.push((length & 0x7F) as u8);
        out.extend_from_slice(body);
    }

    let mut decoder = vec![object_type, 0x15]; // audio stream, reserved bit set
    put_zeros(&mut decoder, 11); // buffer size, max and average bit rate
    if !specific_config.is_empty() {
        descriptor(&mut decoder, 0x05, specific_config);
    }
    let mut stream = vec![0, 0, 0]; // ES_ID, flags
    descriptor(&mut stream, 0x04, &decoder);
    descriptor(&mut stream, 0x06, &[2]); // SLConfig, predefined for MP4

    let mut out = Vec::new();
    full_box(&mut out, b"esds", 0, 0, |out| {
        descriptor(out, 0x03, &stream);
    });
    out
}

/// `dOps`: the `OpusHead` Matroska stores, in the box's byte order.
fn opus_specific_box(head: &[u8]) -> Option<Vec<u8>> {
    let fields = head.strip_prefix(b"OpusHead")?;
    let [
        _version,
        channels,
        skip_low,
        skip_high,
        r0,
        r1,
        r2,
        r3,
        gain_low,
        gain_high,
        family,
        mapping @ ..,
    ] = fields
    else {
        return None;
    };
    // Any family but 0 is followed by two stream counts and a channel map.
    let mapping = match family {
        0 => &[][..],
        _ => mapping.get(..2 + usize::from(*channels))?,
    };
    let mut out = Vec::new();
    mp4_box(&mut out, b"dOps", |out| {
        out.extend([0, *channels, *skip_high, *skip_low]);
        out.extend([*r3, *r2, *r1, *r0, *gain_high, *gain_low, *family]);
        out.extend_from_slice(mapping);
    });
    Some(out)
}

/// `dfLa`: the stream's `STREAMINFO` block, marked as the last.
fn flac_specific_box(private: &[u8]) -> Option<Vec<u8>> {
    const STREAMINFO_BYTES: usize = 34;
    let blocks = private.strip_prefix(b"fLaC")?;
    let (header, rest) = blocks.split_first_chunk::<4>()?;
    let is_stream_info = header[0] & 0x7F == 0 && usize::from(header[3]) == STREAMINFO_BYTES;
    let stream_info = rest.get(..STREAMINFO_BYTES).filter(|_| is_stream_info)?;
    Some(flac_box(stream_info))
}

/// `dfLa`, holding a `STREAMINFO` block alone.
fn flac_box(stream_info: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    full_box(&mut out, b"dfLa", 0, 0, |out| {
        out.extend([0x80, 0, 0, stream_info.len() as u8]);
        out.extend_from_slice(stream_info);
    });
    out
}

const AC3_SYNC_WORD: u32 = 0x0B77;

/// `dac3`, from an AC-3 frame's `syncinfo` and `bsi` (ETSI TS 102 366, F.4).
fn ac3_specific_box(frame: &[u8]) -> Option<Vec<u8>> {
    let mut bits = BitReader::new(frame);
    if bits.read(16)? != AC3_SYNC_WORD {
        return None;
    }
    bits.read(16)?; // crc1
    let sample_rate_code = bits.read(2)?;
    let frame_size_code = bits.read(6)?;
    let bitstream_id = bits.read(5)?;
    let bitstream_mode = bits.read(3)?;
    let channel_mode = bits.read(3)?;
    // Mixing levels, each present only for the layouts they apply to.
    if channel_mode & 1 != 0 && channel_mode != 1 {
        bits.read(2)?;
    }
    if channel_mode & 4 != 0 {
        bits.read(2)?;
    }
    if channel_mode == 2 {
        bits.read(2)?;
    }
    let has_lfe = bits.read(1)?;
    Some(config_box(
        b"dac3",
        &pack_bits(&[
            (sample_rate_code, 2),
            (bitstream_id, 5),
            (bitstream_mode, 3),
            (channel_mode, 3),
            (has_lfe, 1),
            (frame_size_code >> 1, 5),
            (0, 5),
        ]),
    ))
}

/// `dec3`, from an E-AC-3 frame's substreams (ETSI TS 102 366, F.6).
fn eac3_specific_box(frame: &[u8]) -> Option<Vec<u8>> {
    const DEPENDENT: u32 = 1;
    const BLOCKS_PER_FRAME: [u32; 4] = [1, 2, 3, 6];
    const SAMPLES_PER_BLOCK: u32 = 256;
    /// The left and right rear surround pair, the one extension 7.1 uses.
    const REAR_SURROUND_PAIR: u32 = 0b10;

    let mut independent = None;
    let mut dependents = 0;
    let mut rest = frame;
    while !rest.is_empty() {
        let mut bits = BitReader::new(rest);
        if bits.read(16)? != AC3_SYNC_WORD {
            break;
        }
        let stream_type = bits.read(2)?;
        bits.read(3)?; // substreamid
        let size = (bits.read(11)? as usize + 1) * 2;
        let sample_rate_code = bits.read(2)?;
        let blocks_code = bits.read(2)?;
        let channel_mode = bits.read(3)?;
        let has_lfe = bits.read(1)?;
        let bitstream_id = bits.read(5)?;
        if stream_type == DEPENDENT {
            dependents += 1;
        } else if independent.is_some() {
            break; // a second programme, or the next frame
        } else {
            // Code 3 is a reduced rate, always of six blocks.
            let (rate, blocks) = match sample_rate_code {
                0 => (48_000, BLOCKS_PER_FRAME[blocks_code as usize]),
                1 => (44_100, BLOCKS_PER_FRAME[blocks_code as usize]),
                2 => (32_000, BLOCKS_PER_FRAME[blocks_code as usize]),
                _ => (24_000, 6),
            };
            // The rate stated is of everything the frame holds.
            let kilobits = u32_len(frame.len()) * 8 * rate / (blocks * SAMPLES_PER_BLOCK * 1000);
            independent = Some((
                kilobits,
                sample_rate_code,
                bitstream_id,
                channel_mode,
                has_lfe,
            ));
        }
        rest = rest.get(size..).unwrap_or_default();
    }

    let (kilobits, sample_rate_code, bitstream_id, channel_mode, has_lfe) = independent?;
    let mut fields = vec![
        (kilobits, 13),
        (0, 3), // one independent substream
        (sample_rate_code, 2),
        (bitstream_id, 5),
        (0, 1),
        (0, 1), // asvc
        (0, 3), // bsmod
        (channel_mode, 3),
        (has_lfe, 1),
        (0, 3),
        (dependents, 4),
    ];
    fields.push(match dependents {
        0 => (0, 1),
        _ => (REAR_SURROUND_PAIR, 9),
    });
    Some(config_box(b"dec3", &pack_bits(&fields)))
}

#[cfg(test)]
mod tests;
